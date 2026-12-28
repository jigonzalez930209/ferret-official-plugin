# Nearby Devices

Sends files to a phone or another computer on the same network, and receives them, without cables and without the internet.

## First steps

With a phone that has nothing installed:

1. Turn on **Receive files**: in **Settings › Plugins**, or by writing its name in the command palette.
2. Right-click on the files you want to take, or on an empty space, and choose **Phone with a QR Code…**
3. Read the code with the camera of the phone.

A page opens on it to take those files, and to send photos or files to this computer.

## With LocalSend

[LocalSend](https://localsend.org) is free, for Android, iPhone, Windows, macOS and Linux. It goes encrypted.

- **To send**: open LocalSend on the other device, right-click on the files in Ferret and choose **Send to a Nearby Device…** Press **Send** next to the device, and accept on the other one.
- **To receive**: turn on **Receive files**. This computer appears in LocalSend on the others.

## Receiving

- **It asks you each time**: who it is, what it sends and how much. Nothing is saved until you accept.
- The files go to **Downloads**. None is replaced: a repeated name gets a number.
- It is off until you turn it on. While it is on, the bar at the bottom shows it, with a button to stop it.

## If no device appears

- LocalSend has to be open and on the screen: phones put to sleep what is in the background.
- Some guest or office networks do not let the devices see each other.
- A firewall may stop what comes in. Let Ferret, or port 53317, through on private networks.
- **By Its Address…** is for one that does not appear. LocalSend shows its address with the (i) button.
- **Send with its PIN**, if the other device asks for one.

## Good to know

- The page of the QR code goes **without encryption**, because browsers do not trust a computer of a home. Only who has the code can open it, for an hour or until you make another one. On a network of others, use LocalSend.
- With LocalSend, what you send goes only to the device you chose: if another takes its address, nothing is sent.
- The others see the name of this computer.
- Folders go with what they have inside. Links are not sent.
- Receiving needs Ferret 0.33 or newer. The picture of the code, 0.35; before, it gives you the address to write.
