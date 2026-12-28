# Certificates

Select a certificate or a public key and see who it belongs to and whether it is still good, without typing a command.

## What you see

- **Who it is for** and **who signed it**.
- **From when to when** it is valid. If it ends in less than 30 days, it warns you.
- **What it is for**, and whether its key is too weak for today.
- Its **fingerprint**, to compare it with the one you were given.

A file with several certificates, such as a chain, shows each of them: the first 20.

## What it opens

| File | What it is |
|---|---|
| `.pem`, `.crt`, `.cer`, `.der` | Certificates |
| `.csr` | What is sent to ask for one |
| `.crl` | A list of those that are no longer good |
| `.p12`, `.pfx` | A certificate with its key. If it has a password, right-click it and choose **Open with Its Password…** |
| `.pub` | SSH public keys |
| `.asc`, `.gpg`, `.pgp` | OpenPGP public keys |

## Good to know

- **Private keys are never shown**, even when the file has one.
- It only reads the file. It does not check on the internet whether a certificate was revoked.
- `.pem` and `.der` hold the same in two ways, as text and as bytes. Both work.
