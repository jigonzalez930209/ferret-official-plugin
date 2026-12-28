# Encrypt with a Password

Keeps files and folders under a password, to send them or to store them anywhere.

## First steps

1. Select a file, a folder, or several things.
2. Right-click and choose **Encrypt with a Password…**
3. Write a password of 8 characters or more. Several words in a row are better, and easier to remember.

A new file ending in `.age` appears next to them. To open it, right-click on it and choose **Open with its Password…**

## See it without opening it

**See What Is Inside…** asks for the password and shows the list of files, without saving anything.

## For somebody, without telling them a password

1. Ask for their **public key**: it begins with `age1` or `ssh-ed25519`. Many people have one in `.ssh/id_ed25519.pub`.
2. Right-click the file, choose **Encrypt for Somebody…** and paste it. Add yours too, with a comma, if you want to open it again.

Only who has the private key opens it, with **Open with My Key…**

## Good to know

- **If you forget the password, nobody can open the file.** Neither Ferret nor anybody else keeps it.
- **The original is still there, without a password.** Delete it yourself if you do not want it, once you have checked that the new one opens.
- A folder, or several things, are kept together in a ZIP. The links in them are left out.
- The password is seen while you write it.
- It is the open [age](https://age-encryption.org) format: whoever gets the file can open it with other programs, without Ferret.
- The name of the file is not hidden, only what is inside.
