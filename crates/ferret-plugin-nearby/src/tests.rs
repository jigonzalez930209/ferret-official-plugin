//! Against a device made here, without encryption. With the real LocalSend it is tried in
//! the end to end tests.
use super::*;
use std::io::Write as _;
use std::net::{SocketAddr, TcpListener};
use std::sync::mpsc;

/// Answers each request with the next of `answers`, and tells what was asked.
fn device(answers: &[(u16, &str)]) -> (Device, mpsc::Receiver<(String, Vec<u8>)>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address: SocketAddr = server.local_addr().unwrap();
    let answers: Vec<_> = answers.iter().map(|(s, b)| (*s, (*b).to_owned())).collect();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for (status, body) in answers {
            let (mut line, _) = server.accept().unwrap();
            tx.send(http::read_request(&mut line).unwrap()).unwrap();
            write!(
                line,
                "HTTP/1.1 {status} x\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let device = Device {
        alias: "Phone".into(),
        model: String::new(),
        address,
        https: false,
        fingerprint: "x".into(),
    };
    (device, rx)
}

fn run_to(
    device: &Device,
    action: &str,
    paths: &[PathBuf],
    input: &str,
) -> Result<Response, String> {
    run(&Params {
        action: action.into(),
        paths: paths.to_vec(),
        target: Some(serde_json::to_string(device).unwrap()),
        input: Some(input.into()),
        ..Default::default()
    })
}

#[test]
fn files_go_one_by_one() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("ñ b.jpg"));
    std::fs::write(&a, "kiwi").unwrap();
    std::fs::write(&b, "").unwrap();
    let yes = r#"{"sessionId":"s 1","files":{"0":"t&0","1":"t1"}}"#;
    let (phone, asked) = device(&[(200, yes), (200, ""), (200, "")]);
    let r = run_to(&phone, "to", &[a.clone(), b.clone()], "").unwrap();
    assert_eq!(r.message.as_deref(), Some("2 files sent to Phone"));
    let (what, body) = asked.recv().unwrap();
    assert_eq!(what, "POST /api/localsend/v2/prepare-upload HTTP/1.1");
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["files"]["1"]["fileName"], "ñ b.jpg");
    assert_eq!(body["files"]["0"]["size"], 4);
    assert_eq!(body["info"]["version"], "2.0");
    let (what, body) = asked.recv().unwrap();
    assert!(
        what.contains("upload?sessionId=s%201&fileId=0&token=t%260 "),
        "{what}"
    );
    assert_eq!(body, b"kiwi");

    // It only wants one of them.
    let (phone, _asked) = device(&[(200, r#"{"sessionId":"s","files":{"0":"t"}}"#), (200, "")]);
    let r = run_to(&phone, "to", &[a, b], "").unwrap();
    assert_eq!(r.message.as_deref(), Some("1 file sent to Phone"));
    assert!(format!("{:?}", r.blocks).contains("1 not taken"));
}

#[test]
fn a_no_is_told_and_a_pin_is_asked() {
    let dir = tempfile::tempdir().unwrap();
    let a = [dir.path().join("a.txt")];
    std::fs::write(&a[0], "kiwi").unwrap();
    let (phone, _asked) = device(&[(403, ""), (401, ""), (401, ""), (409, "")]);
    assert!(
        run_to(&phone, "to", &a, "")
            .unwrap_err()
            .contains("did not accept")
    );
    let r = run_to(&phone, "to", &a, "").unwrap();
    let PreviewBlock::Choices { items } = &r.blocks[1] else {
        panic!("{r:?}");
    };
    assert_eq!(items[0].action, "to-pin");
    let r = run_to(&phone, "to-pin", &a, "12 3").unwrap();
    assert!(format!("{r:?}").contains("not its PIN"));
    assert!(
        run_to(&phone, "to-pin", &a, "1")
            .unwrap_err()
            .contains("busy")
    );
    let asked: Vec<_> = _asked.iter().take(3).map(|a| a.0).collect();
    assert!(asked[2].contains("?pin=12%203 "), "{}", asked[2]);
    // Nobody is there now.
    assert!(
        run_to(&phone, "to", &a, "")
            .unwrap_err()
            .contains("connection was lost")
    );
}

#[test]
fn only_nearby() {
    assert!(devices::address("192.168.1.20").is_some_and(|a| a.port() == 53317));
    assert!(devices::address(" 10.0.0.4:8080 ").is_some_and(|a| a.port() == 8080));
    for bad in ["8.8.8.8", "example.com", "", "192.168.1"] {
        assert!(devices::address(bad).is_none(), "{bad}");
    }
    let far = Device {
        alias: String::new(),
        model: String::new(),
        address: "8.8.8.8:53317".parse().unwrap(),
        https: true,
        fingerprint: "x".into(),
    };
    assert!(run_to(&far, "to", &["/etc/hostname".into()], "").is_err());
}

/// Each system has its own name for the error of who goes silent.
#[test]
fn one_without_encryption_that_goes_silent_is_there() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (silent, _) = listener.accept().unwrap();
        let (mut line, _) = listener.accept().unwrap();
        drop(silent);
        crate::http::read_request(&mut line).unwrap();
        let body = r#"{"alias":"Kiwi"}"#;
        write!(
            line,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    let us = devices::ourselves(1).unwrap();
    let second = std::time::Duration::from_secs(1);
    let device = devices::ask(address, &us, second).unwrap();
    assert!(device.alias == "Kiwi" && !device.https);

    let nobody = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    assert!(devices::ask(nobody, &us, second).is_none());
}
