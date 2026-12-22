# Certificates

Select a certificate and see who it belongs to and whether it is still good, without typing a command.

## What you see

- **Who it is for** and **who signed it**.
- **From when to when** it is valid.
- Its **fingerprint**, to compare it with the one you were given.

A file with several certificates, such as a chain, shows each of them: the first 20.

## Good to know

- **Private keys are never shown**, even when the file has one.
- It only reads the file. It does not check on the internet whether a certificate was revoked.
- `.pem` and `.der` hold the same in two ways, as text and as bytes. Both work.
