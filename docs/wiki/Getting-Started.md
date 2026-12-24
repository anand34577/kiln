# Getting started

This page takes you from nothing to a sketch you compiled, and then to one you uploaded. It
assumes no terminal and no previous Arduino experience. If you already use the Arduino IDE,
only the first section is new.

## 1. Install

**Windows 10 or 11**

1. Open [Releases](https://github.com/anand34577/kiln/releases) and download
   `kiln-0.9.0-windows-x86_64-setup.exe`.
2. The installer is unsigned. Check the source and checksum before running it.
3. The installer asks where to put the program and whether to add a desktop shortcut and a
   `PATH` entry. Both are optional. It does not need administrator rights.
4. Finish, then start **Kiln** from the Start menu or the shortcut.

If you would rather not install anything, download the `.zip` instead, extract it to a folder
you can write to, and run `kiln.exe` inside. A folder on a USB stick works too.

**Linux and macOS**

Download the Linux x86-64 or macOS Apple silicon archive, extract it, and run the `kiln` binary inside. On
macOS the build is not notarized, so the first launch needs **Open** from the Finder context
menu, or System Settings > Privacy & Security > **Open Anyway**.

## 2. The first launch

The first run copies the bundled toolchain into your user data folder. **Toolchains** shows a
progress row while it happens. It takes a few seconds and about 340 MB, and it happens once;
later launches reuse the copy.

You know it worked when the status bar stops saying "preparing" and **Tools** lists Arduino
CLI as found. On Windows this step needs no network at all.

## 3. Your first sketch

1. On the start screen, choose **Try Blink**. Kiln writes an editable copy to your sketchbook
   folder and opens it.
2. Look at the header. The board is already **Arduino Uno**, and the file is `Blink.ino`.
3. Click **Verify** (Ctrl+R). The Output tab fills with compiler lines and ends with
   something like:

   ```
   Sketch uses 924 bytes (2%) of program storage space.
   Global variables use 9 bytes (0%) of dynamic memory.
   ```

4. If the numbers appear, your toolchain works. If the Output ends with an error instead,
   see [Troubleshooting](Troubleshooting).

### See it run, with no board

A compiled sketch can run on the simulated Uno in the same window.

1. Open **Tests** in the bottom dock.
2. In **Expected serial text**, type `led:1`.
3. Choose **Build & simulate**.

Kiln compiles the sketch, runs it on a simulated Uno, and reports whether the sketch printed
`led:1`. Change the text to something the sketch never prints and run it again: the failure
shows the output it did capture. That is the whole trick behind testing a sketch without
hardware.

## 4. Your first upload

You need a board, a USB cable, and, for clone boards, the USB driver the seller mentions.

1. Plug the board in. It appears in the header's port list within a second or two, with its
   name if Kiln recognises it.
2. Check the board in the header matches the one in your hand. If it does not, open **Boards**
   in the left rail and pick the right one.
3. Press **Upload** (Ctrl+U). With no port selected, a guide opens. It lists the board as soon as
   you plug it in, names a missing Windows driver, uploads, and opens Serial at the right speed. You
   can also open it with **Guided first upload** in the command palette (Ctrl+K).
   If the serial monitor is open on that port, Kiln closes it for
   the upload and reopens it afterwards.
4. The board restarts when the upload finishes. For Blink, the LED near pin 13 blinks once a
   second.

If the port list stays empty, the board is not being seen by the system; see
[Troubleshooting](Troubleshooting#the-port-list-is-empty).

## 5. Where your files are

- **Sketches** live in your sketchbook folder. **Preferences > Build** shows the path, and
  Kiln creates it if it is missing.
- **Settings** live in the platform's configuration folder, in `settings.toml`. On Windows
  that is `%APPDATA%\kiln\kiln\config\settings.toml`.
- **Per-project state** lives in a `.kiln` folder beside the sketch: the build, the session,
  the recorded sizes and the stamps that speed up repeat builds. Keep it private.
  Save any recovered edits before removing session data.

## Before sharing a project

When Kiln creates a Git repository and there is no existing `.gitignore`, it excludes
local builds, secret headers named `arduino_secrets.h` and `kiln_secrets.h`, environment
files, common private keys, logs and serial recordings. Keep `.env.example` free of
real values. Existing ignore files and tracked files are unchanged. Review the staged
diff and remove any credentials embedded in sketches or configuration files.

## Next

- [Boards and cores](Boards-and-Cores): other chips, and what needs a download.
- [Building and uploading](Building-and-Uploading): what Verify, Rebuild and Upload each do.
- [Debugging](Debugging): stop on a line and step through the sketch.
