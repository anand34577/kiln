# Programming and verifying a board with Kiln

Open the project dashboard above the editor. Use **Back to code** to return to the sketch. The [MCP guide](mcp.md) lists tool arguments and approval rules.

## Pick a physical board

1. Select the exact board and any processor, partition or flash options in Boards. Select the USB port in Devices. A serial adapter description alone cannot identify a board revision.
2. If the device exposes a unique USB serial number, use **Remember** to name it. The identity combines vendor ID, product ID and serial number. A device that changes identities in bootloader mode may need manual reselection.
3. Under **Builds**, save a profile with a target, baud rate, warning level and memory budgets. Applying a profile respects a pinned Arduino target. Profiles stay on this computer. The agent tool `bench_profile` reads saved settings, so allow a moment for the dashboard to save changes.
4. Use **Verify** before uploading. Arduino builds recheck a bound USB identity immediately before calling the vendor uploader. PlatformIO runs a combined command and can only be checked at launch. Keep the board connected throughout the operation.

Kiln reserves each active serial port across projects for the current user. If another Kiln window owns a port, close its monitor or wait for its upload to finish. Other applications can still occupy the device.

An unnumbered adapter offers port-only selection. Inspect the physical device after any reconnection. Duplicate IDs are ambiguous and can block an upload. A device ID is a selection aid, not proof of authenticity. Desktop Arduino uploads ask the core to verify the write. The actual verification behavior depends on the uploader. Check the running program afterward.

## Test a repeating serial message

Open Blink and use the Uno target. Without hardware, use **Tests → Build & simulate** with expected text `led:1`. With the correct hardware already programmed, set 115200 baud and open the monitor. In **Serial lab** add `led:1`, then `led:0`, then select **Run on monitor**. A pass means both strings arrived in order. A timeout gives the count reached. Expand the report to see raw text and the next missing expectation.

- The desktop uses five seconds. MCP `serial_suite` accepts 1–30,000 ms, up to 32 literal expectations, 256 UTF-8 bytes each, and 64,000 total input bytes. Input already queued can satisfy a check. A pass alone cannot prove a reset just occurred.
- The active reader consumes serial data. Samples consumed by a suite do not reach the plot, monitor or recording. Run recording and assertions separately when you need a complete trace.
- Saved commands and checks are stored locally as plain text. Keep credentials out of both. Load a command into Serial, review its line ending, then send it explicitly.
- Enter a stop trigger before starting **Record A**. Recording ends after the USB frame containing the match, including a match spanning frames. Without a match it continues until manually stopped. Recordings split automatically before exceeding 32 MiB or 500,000 frames. Replay each segment separately. After `capture.krec` the next file is `capture.0002.krec`. An existing filename stops recording without overwriting anything. Monitor free space during long captures.

## Diagnose a failure

**Assistant → Diagnose** prepares a read-only question. Review provider and context before sending. The agent can use `debug_context` for compiler evidence, pin issues and a supplied trace. A session's last build can differ from the selected target or device. Check the actual firmware before interpreting addresses.

**ESP32** inspects a project-relative CSV and the last 64 KiB of monitor text. It reports the latest reset line, recognizable crashes and the most recent build size. It does not read the physical chip. Explicit offsets are checked for overlap. Blank offsets remain unknown. The CSV can differ from the layout selected by the core. Check the actual compiled partition table before recovery.

**Components** finds examples by part, signal or library. Creating one opens a new copy. Wiring notes cover signal names only. Consult the exact component and board documentation for power, level shifting, current limits and grounding. **Wiring** overlays detected code usage and copies a tab-separated table. Static analysis can miss dynamic pin choices.

## Archive and recover firmware

1. Verify a known working build in the desktop. In **Releases** give it a semantic version such as `1.0.0`. Choose **Archive in project** to save under `.kiln/firmware-1.0.0` and fill the inspection path, or select a separate parent with **Archive release**. Store a separate backup. Firmware and ELF files may contain secrets. Keep those archives out of public source control.
2. Review the archive source and board revision. The default manifest is unsigned. Enable the optional signer policy below to require a signature. Matching hashes cannot establish trust in an unknown archive.
3. Enter the relative folder name, such as `firmware-1.0.0`, and select **Inspect release**. The sketch folder name must still match the archived image name.
4. Select the matching board including options, and a unique USB device. Back up device data and close other programs using the port. **Replace firmware and verify** writes the selected images. Never disconnect during programming.
5. Check the resulting report and serial behavior. Monitor reconnection failure alone does not mean the upload failed.

Recovery supports Arduino AVR sketch HEX and standard Espressif `esp32:esp32:esp32`, `esp32c3` and `esp32s3` targets. ESP recovery replaces the bootloader, partition table and app. The installed core contributes its own uploader and supporting files. Use a compatible core and check layout compatibility. A layout change may make existing data inaccessible. Full erase is refused for the standard EraseFlash=all option. This procedure cannot recover a board that fails to enter its bootloader.

### Require a trusted signer

A maintainer can sign an archive with an existing OpenSSH signing key. Review the target, version and file hashes before signing. Keep the private key outside the repository. From the archive directory run the following command, replacing the key path.

```sh
ssh-keygen -Y sign -f /path/to/signing_key -n kiln-firmware manifest.json
```

Keep `manifest.json.sig` beside the original manifest. On the reviewing machine, create an OpenSSH allowed signers file outside the project with the identity `firmware` followed by a space and the trusted public key. Obtain that key independently of the archive. Set `KILN_FIRMWARE_SIGNERS` to the absolute path of the file before launching each desktop or MCP process. The system OpenSSH installation must support `ssh-keygen -Y verify`. When the variable is set, a missing signature, untrusted signer or changed manifest prevents inspection and recovery. Without the variable Kiln checks file integrity only. This policy covers firmware archives, not the operating system installer or the update feed.

### PlatformIO recovery

Select the exact original environment and enable PlatformIO builds in Preferences after reviewing the package policy. Use a new archive with a configuration digest. Keep `platformio.ini` byte for byte, including line endings. Use the Arduino framework and a simple environment section without custom scripts, local board definitions or inherited options. Remove custom PlatformIO build and uploader environment overrides. Inspect the target, images and device before choosing **Replace archived firmware on device**.

| Board ID | Platform | Recovery contract |
| --- | --- | --- |
| `uno`, `nanoatmega328`, `nanoatmega328new`, `megaatmega2560` | `atmelavr` or an exact numeric version | Archived `firmware.hex`. Prefer a pinned version. |
| `esp32-c3-devkitm-1` | `espressif32@6.9.0` | Default 4 MB layout only. Replaces archived bootloader, partition table and app. Uses the checksum-pinned framework OTA initializer and resets OTA selection. Back up data first. |
| `blackpill_f103c8` | `ststm32@12.1.1` | Requires `upload_protocol = serial` and the STM32 serial bootloader. Verify the USB serial adapter and boot mode. Kiln checks the vector table and the 64 KiB image limit. |

Kiln stages the checked files in an isolated project and requests a no-build upload. PlatformIO may install packages. The vendor uploader controls verification. These recipes passed host checks without flashing a board. Other layouts require separate review.

### UF2 inspection and Pico recovery

Kiln checks the archive digest, block numbering, family, size and address overlap against the [UF2 format](https://github.com/microsoft/uf2). Only standard single-family flash images are supported. MCP inspection never writes to a drive.

Desktop copying is limited to the original Pico target `rp2040:rp2040:rpipico` with a contiguous 256-byte-block RP2040 image inside the 2 MiB flash window. Back up device data. Disconnect other boards and confirm the exact hardware. Follow [Raspberry Pi BOOTSEL instructions](https://www.raspberrypi.com/documentation/microcontrollers/raspberry-pi-pico.html). Choose the volume root, review the displayed path and digest, then explicitly confirm replacement. Kiln rechecks the archive, board, family, layout and `INFO_UF2.TXT` before creating `KILN.UF2`. An existing destination is never replaced. The volume marker cannot distinguish two devices of the same family. A successful copy is not device readback. The drive may disappear on reboot. Check serial output before retrying.

## MicroPython

Open a folder with `main.py` or create the **MicroPython** starter. A folder with `platformio.ini` or Arduino sketches takes precedence. Use a separate directory.

1. Install Python 3 on PATH. **Check syntax** compiles a temporary copy of each selected module without executing it. Device imports, available memory and MicroPython-specific syntax still need device testing.
2. By default Kiln includes root `.py` files except `boot.py`, plus nested modules in `lib/`. Hidden files and directories, links and Python caches are skipped. Review for credentials and host-only scripts. To choose exactly what goes on the board, create `kiln-micropython.json` in the project root. For example, use `["main.py","drivers/__init__.py","drivers/motor.py","config.py"]`. Always include `main.py`. Include `boot.py` only if you intend to replace the boot script.
3. Use forward slashes and simple ASCII names with letters, digits, underscores or hyphens. Limits are 64 files, 120 characters per relative path, 2,000,000 bytes total and 16 KiB for the JSON list. Avoid names that differ only by case. Unlisted files already on the device stay there.
4. **Review files** saves edits. Check every name, byte count and checksum before selecting **Deploy**. Toolbar Upload also opens this review. Changes after review require another review. Install `mpremote` on PATH and use a board running MicroPython with `os`, `hashlib.sha256` and `binascii`. Back up the device and allow enough space for both old and staged data.
5. The helper stages files under `.kiln-transfer`, checks SHA-256, retains originals during promotion and checks the new copies. Modules are installed alphabetically with `main.py` last. Kiln requires a successful process exit and a matching completion receipt. Reset only after success. **Open REPL** opens Serial. Use **Interrupt** to stop a running program. Send a line such as `print(2 + 2)` with CR or CRLF. **Soft reset** restarts the interpreter.

### Terminal deployment

Run `kiln call micropython_plan '{}' --project .` from the project directory and review every path. Get the port and identity with `kiln call list_ports '{}' --project .`. When ready to write, use `kiln build --project . --upload --port PORT --usb-id ID --sha256 DIGEST` with the actual values. Copy the top-level digest, not a per-file hash. A changed file requires another review. Leave off `--usb-id` only for a manually checked unnumbered adapter.

### Interrupted deployment

If a normal rename fails the helper attempts to restore originals. Power loss, a disconnected port or cancellation can leave a partial update. Avoid resetting or editing device files. Reconnect the same board, restore the same local files, review again and retry the same plan. The next authorized attempt rolls back a pending promotion or finishes cleanup of a completed one. It then restages the files. Empty directories may remain. If the marker differs, storage is damaged or cleanup fails, preserve the transfer directory and backups for manual inspection. There is no guarantee of atomicity across a power loss. For automation use the [MCP procedure](mcp.md).

See the [developer guide](DEVELOPING.md) for reproducible test commands.
