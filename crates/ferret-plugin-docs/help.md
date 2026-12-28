# Documents

Read a document as it will be printed, without starting Word or LibreOffice.

## What you see

Its **pages**, one under another: the letters, tables, pictures, headers and margins. **Every page** is drawn when you get to it, and always sharp. Before Ferret 0.32, only the first 30.

When the document has headings, **Contents**, next to the number of the page, goes to each one (Ferret 0.34.1).

| File | From |
|---|---|
| `.docx`, `.doc` | Microsoft Word |
| `.odt`, `.fodt` | LibreOffice and OpenOffice |
| `.rtf` | Almost any word processor |

To read more closely, use <kbd>Ctrl</kbd> and the wheel, or press <kbd>Shift</kbd>+<kbd>Space</kbd> for the whole window. The search of the previewer goes to the page of the word.

## Create a PDF

Right-click the document and choose **Create PDF**. The PDF is next to it, with its links and its headings. It also makes one from **Markdown** (`.md`), with its tables, its code and the pictures of its folder. From Ferret 0.32.

## Good to know

- If you do not have a font of the document, a similar one is used, and a line may end in another place.
- A document protected with a password cannot be shown.
- Your document never changes. To change it, open it with <kbd>Enter</kbd>.
- It uses the engine of [WordCraft](https://github.com/storytold/wordcraft).
