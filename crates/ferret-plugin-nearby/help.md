# Nearby Devices

Sends files to a phone or another computer on the same network, and receives them, without cables and without the internet.

## First steps

With a phone that has nothing installed:

1. Right-click on the files you want to take, or on an empty space, and choose **Receive or Share with a QR Code…**
2. If it asks, press **Turn On “Receive files”**. If Ferret says that the firewall stops the others, press **Let Them In**.
3. Read the code with the camera of the phone.

A page opens on it to take those files, and to send photos or files to this computer.

## With LocalSend

[LocalSend](https://localsend.org) is free, for Android, iPhone, Windows, macOS and Linux. It goes encrypted.

- **To send**: open LocalSend on the other device, right-click on the files in Ferret and choose **Send to a Nearby Device…** Press **Send** next to the device, and accept on the other one.
- **To receive**: turn on **Receive files**, in **Settings › Plugins** or by writing its name in the command palette. This computer appears in LocalSend on the others.

## Receiving

- **It asks you each time**: who it is, what it sends and how much. Nothing is saved until you accept.
- The files go to **Downloads**. None is replaced: a repeated name gets a number.
- While they come you see how far they are, with a button to cancel. At the end, another one goes to them.
- It is off until you turn it on. While it is on, the bar at the bottom shows it, with a button to stop it.

## If nothing comes in

- **The firewall** is the usual cause: this computer can send, but nothing reaches it. Ferret 0.40 says so and offers to open it. By hand, let in port 53317, TCP and UDP, from your own network. With `ufw`: `sudo ufw allow from 192.168.0.0/16 to any port 53317`
- **See What Has Happened**, in the window of the code, tells who has reached this computer and why something failed.
- If LocalSend is open on this computer too, it has the usual port. Close it.
- Accept while the phone is still waiting, with its screen on.

## If no device appears

- LocalSend has to be open and on the screen: phones put to sleep what is in the background.
- Some guest or office networks do not let the devices see each other.
- **By Its Address…** is for one that does not appear. LocalSend shows its address with the (i) button.
- **Send with its PIN**, if the other device asks for one.

## Good to know

- The page of the QR code goes **without encryption**, because browsers do not trust a computer of a home. Only who has the code can open it, for an hour or until you make another one for other files. On a network of others, use LocalSend.
- With LocalSend, what you send goes only to the device you chose: if another takes its address, nothing is sent.
- The others see the name of this computer.
- Folders go with what they have inside. Links are not sent.
- Receiving needs Ferret 0.33 or newer. The picture of the code, 0.35; before, it gives you the address to write.
