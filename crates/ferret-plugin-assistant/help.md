# Local AI Assistant

Summarizes documents, answers questions about them, and proposes names and folders, with a language model that runs on this computer. Your documents are not sent to anybody.

## First steps

1. Install [Ollama](https://ollama.com/download), which is free.
2. In a terminal, download a model: `ollama pull qwen3:8b`, or `ollama pull qwen3:4b` for a computer with less memory. A model takes several gigabytes.
3. Right-click on a document and choose **Summarize**.

If you already use LM Studio or llama.cpp, start their local server and the plugin finds it.

## What you see

- **Summarize**: what the document is, and its main points.
- **Ask about It…**: write a question, and it looks for the answer in the document.
- **Suggest Names**: a name for each file, from what it says. Useful for `scan0001.pdf`.
- **Propose How to Organize It**, on a folder: subfolders for its loose files, by their names.
- **Another Model**, if you have several.

## Nothing changes without your yes

The names and the folders are a proposal. Ferret shows the list, you take away the mark of what you do not like, and it only changes when you press **Apply the changes**. <kbd>Ctrl</kbd>+<kbd>Z</kbd> takes it back.

## Good to know

- **It can be wrong**, and say it with great confidence. Check what matters in the document. Larger models make fewer mistakes.
- It reads text, Word, LibreOffice, PowerPoint, Excel, PDF and web pages. It does not see pictures or scans: read those first with **Text in Images**.
- A long document is read in parts and takes longer. Of a very long one, only the beginning is read.
- The first time is slower: the model has to be put in the memory.
- It asks for permission to use the network because the model is reached that way, but it only talks with this computer (127.0.0.1). The cloud models of Ollama are not used.
