# Subtitles and Transcription

Writes down what is said in a video or a recording. It listens on this computer: your files are never sent anywhere.

## First steps

1. It needs **FFmpeg**, a free program. If it is missing, the plugin tells you how to install it.
2. Right-click on a video or a recording and choose **Make Subtitles**, **Write Down What Is Said** or **Subtitles in English**.
3. The first time, choose the model that listens. It is downloaded once and stays on this computer.
4. A panel shows how far it is, with a **Cancel** button. You can go on using Ferret.

## What you see

- **Make Subtitles** saves an `.srt` next to the video, with the same name: most players show it by themselves.
- **Write Down What Is Said** saves a `.txt`, in paragraphs.
- **Write Down Who Says What** saves a `.txt` with `Person 1`, `Person 2`… and the moment each one begins. For interviews, meetings and lessons.
- **Subtitles in English** translates what is said, from any language, and saves an `.en.srt`.
- A window shows the text and the language it has heard. **Another Model** does it again with a different one.

## The models

- **Balanced** (181 MB): good for most.
- **The best** (547 MB): makes the fewest mistakes. It does not translate.
- **Quick** (57 MB) and **The smallest** (31 MB): for clear voices, or an old computer.

They are those of [whisper.cpp](https://github.com/ggml-org/whisper.cpp), downloaded from Hugging Face and checked. To tell voices apart it also downloads one of [WeSpeaker](https://github.com/wenet-e2e/wespeaker) (25 MB, licence CC-BY-4.0). The voices are not kept. Uninstalling the plugin deletes the models.

## Good to know

- **It can mishear**, above all names, numbers, people who speak at the same time and long silences. Read it before you use it.
- **It tells who speaks by the voice**, and can get that wrong too: with voices that are alike, very short sentences or two people at the same time. It does not know their names: change them with **Find and Replace** in your editor.
- One hour can take from a few minutes to more than an hour, depending on the model and the computer.
- The computer needs a processor of 2013 or later (with AVX2).
- Nothing is replaced: if the file is there already, the new one gets a number.
