# Local AI Assistant

Summarizes documents, answers questions about them, describes pictures, takes their data out into Excel, and proposes names and folders, with a language model that runs on this computer. Your documents are not sent to anybody.

## First steps

1. Install [Ollama](https://ollama.com/download), which is free.
2. In a terminal, download a model: `ollama pull qwen3:8b`, or `ollama pull qwen3:4b` for a computer with less memory. A model takes several gigabytes.
3. Right-click on a document and choose **Summarize**.

If you already use LM Studio or llama.cpp, start their local server and the plugin finds it.

## What you see

- **Summarize**: what the document is, and its main points.
- **Ask about It…**: write a question, and it looks for the answer in the document. With several selected there is a single answer, which says in which file each thing is.
- **Ask about Its Documents…**, on a folder: the same with all it has, also in its subfolders.
- **Describe the Picture**: what is seen in a photo, and the text in it.
- **Take Data out to Excel…**: write which data you want, such as `date, company, total`, and it makes a sheet with a row for each document. Useful for a pile of invoices or receipts.
- **Suggest Names**: a name for each file, from what it says. Useful for `scan0001.pdf` and `IMG_2034.jpg`.
- **Propose How to Organize It**, on a folder: subfolders for its loose files, by their names.
- **Another Model**, if you have several.

## Nothing changes without your yes

The names and the folders are a proposal. Ferret shows the list, you take away the mark of what you do not like, and it only changes when you press **Apply the changes**. <kbd>Ctrl</kbd>+<kbd>Z</kbd> takes it back.

## Good to know

- **It can be wrong**, and say it with great confidence. Check what matters in the document. Larger models make fewer mistakes.
- It reads text, Word, LibreOffice, PowerPoint, Excel, PDF and web pages. It does not see scans in PDF: read those first with **Text in Images**.
- **For pictures you need a model that sees**, such as `ollama pull qwen3-vl:4b-instruct`, with about 6 GB of memory. If you have one, it is used for them by itself.
- With many documents it only reads the parts that speak of your question, up to 200 files. The data table takes up to 60 at a time.
- It asks for permission to write only to save that sheet, always in a new file.
- A long document is read in parts and takes longer. Of a very long one, only the beginning is read.
- The first time is slower: the model has to be put in the memory.
- It asks for permission to use the network because the model is reached that way, but it only talks with this computer (127.0.0.1). The cloud models of Ollama are not used.
