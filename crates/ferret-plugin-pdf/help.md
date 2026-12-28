# PDF

Read a PDF in the previewer, and merge, split, turn, shrink or protect it.

## What you see

**Every page**, drawn when you get to it and always sharp, however much you enlarge it. To read in the whole window, press <kbd>Shift</kbd>+<kbd>Space</kbd>. The search goes through the whole document.

**Contents**, next to the number of the page, goes to each chapter, if the document has bookmarks (Ferret 0.34.1).

Before Ferret 0.32, only the first 30 pages.

## Put the pages in order

In the whole window, press **Put the pages in order** in the bar. Every page is there, small:

- **Drag** one, or several, to another place. <kbd>Ctrl</kbd> and <kbd>Shift</kbd> choose several, as with files.
- <kbd>Del</kbd> takes away the chosen ones, and the arrows turn them.
- **Save a copy** makes a new PDF next to this one, with its links and bookmarks.

It needs Ferret 0.34.1.

## Fill in a form

A PDF with fields says **Fill in the form** in the previewer. Write over its pages, and **Save a copy**: the original does not change. It needs Ferret 0.34.1.

What the document itself would calculate, as a total, is not calculated here: write it.

## Check the signatures

A signed PDF has the button **Check the Signatures** over its pages (Ferret 0.34.1), and also in **PDF Tools…**: who signed it, when, and whether the document has changed since. It is done on this computer, and nothing is sent.

It does not tell whether the signer is who they claim to be, or whether the certificate was revoked.

## The tools

1. Select one PDF, or several.
2. Right-click them and choose **PDF Tools…**
3. Press the button of what you need.

| With one PDF | What it does |
|---|---|
| **Extract Pages…** | A PDF with only the pages you write, in that order: `1-3, 5` |
| **Remove Pages…** | A PDF without the pages you write |
| **One File per Page** | A folder with a PDF for each page |
| **Save the Pages as Pictures…** | PNG or JPG, for the screen, to read or to print. From Ferret 0.33 |
| **Turn Right**, **Turn Left** | Turns all the pages |
| **Make Smaller** | Reduces large photos and packs the rest |
| **Protect with a Password…** | Nobody opens it without the password |
| **Remove the Password…** | You need to know it |

With several selected you can **Merge** them. They are joined by name, in the order the window shows, with a bookmark for each one.

To make a PDF with photos or scans, select the images and choose **Create PDF from Images**.

## Good to know

- **Your files are never changed.** Each tool saves a new one next to them.
- Turning or cutting a signed PDF leaves the new one without a valid signature.
- The password is seen while you type it. If you forget it, the file cannot be opened.
- **Make Smaller** saves nothing when there is nothing to gain.
