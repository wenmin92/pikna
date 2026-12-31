# Quality and robustness

Pikna has to open all kinds of files of unknown origin, so robustness got dedicated work. This page lists the layers and what each one can stop.

## Automated tests

- More than four thousand test functions (some compile only on one platform), run by CI on every push on Windows, Linux (x86_64 and ARM64) and macOS.
- Format check: `cargo fmt --all -- --check`.
- Static check: `clippy -D warnings`, which must pass both with the default features and with all optional features turned off (`--no-default-features`).
- Size gate: the build fails if the finished program is over its budget; see [Size](size.md).
- Smoke tests of the finished program: it starts, the icon and version information are there, and “register as default viewer” and its undo make a round trip through the real registry (Windows) or desktop files (Linux). On macOS the program is packed into an app bundle, and the checks cover Info.plist (version, document types), the icon, the signature and the executable; then the program inside the bundle converts one image and reads the text in one image (without opening a window). On Windows the system’s own recognition also reads a sample in block letters (on a machine with no recognition language installed, the check only confirms that it explained the reason). On Linux a stand-in tesseract exercises the whole sequence of “find the program, write a temporary image, run it, read the output, clean up”. On Windows the experimental one-click set-as-default is also tried (for `.png` only; both “set” and “not accepted” count as correct, and what matters is that after `--undo` the previous default app is back and nothing is left behind).
- Third-party license allowlist check: the license of every crate linked into the finished program must be on the allowlist.

## Fuzzing

Pikna ships its own deterministic mutation engine (truncating, flipping bits, splicing, inserting format keywords…), and it has been run against all of these:

- every decoder and every archive reader;
- the lossless JPEG reader and writer;
- the EXIF, XMP, IPTC and MakerNote parsers;
- the configuration file, the command line and wildcards;
- clipboard data.

The requirement: bad data only returns an error. No panic, no hang, no disproportionate memory use.

What it found, all fixed:

- control characters sneaking into the text of the details panel;
- a WebP metadata chunk header altered to 4 GiB, and the decoding library allocating 4 GiB as told;
- a forged size in a JPEG header (a three-byte corruption made a file of a few dozen KB take 1.2 GiB);
- a wrong condition in wildcard matching;
- a quadratic slow path in the self-check when changing the configuration;
- missing memory checks in command-line conversion.

For usage and environment variables, see the start of [`crates/pikna/src/fuzz.rs`](../../crates/pikna/src/fuzz.rs).

## Memory

Before each step of opening, editing, saving or converting, Pikna estimates how much memory it needs and compares that with what the machine has available right now. If there is not enough, it says so honestly (“Out of memory”) instead of letting the system kill the process and take your unsaved edits with it.

This check exists on all three platforms. Windows and Linux read the “available memory” the system reports (Linux also honors a container’s limit). macOS has no ready-made number, so the estimate is built from the kernel’s page statistics: free, inactive, purgeable and file-cache pages all count as memory that can be freed. The estimate is generous and only stops what is clearly impossible; when in doubt it lets the operation through. This estimate has only been confirmed on the CI Mac, where it can be read and never exceeds the installed memory; nobody has measured how accurate it is under various kinds of memory pressure. If you get an “Out of memory” on a Mac that should not have happened (or one that should have happened and did not), please [tell us](https://github.com/wenmin92/pikna/issues/new/choose).

## Isolation

**Corrupt files**: decoding libraries occasionally panic on bad data. Every worker thread that hands a file to a decoder has a safety net, so a bad image affects only that one file, and the same goes for a bad image encountered during preloading.

**SVG, PDF and metafiles** are “descriptions to be executed”, and a safety net does not cover them:

- a file of a few dozen KB can make a rendering library recurse until the stack overflows, eat tens of GB of memory, or compute for minutes;
- metafiles are replayed by the system’s GDI+, and the system’s parsing code should not live or die with the interface either.

So they are rendered in a separate process of Pikna’s own:

- that process has a memory limit and a time limit; if something goes wrong, only it is lost, and the main process receives a one-line reason;
- when you move to another image, anything not yet drawn is abandoned on the spot;
- it reads no external file they reference and runs no script, and embedded images are measured before they are decoded;
- before a metafile is handed to the system, every record is checked first, and only records that draw or change the drawing state get through; anything that reads an external file (a color profile, an embedded metafile) or touches a printer or OpenGL is dropped.

**Text recognition**: `osascript` on macOS and tesseract run as separate processes, each with a time limit (computed per piece when the image is cut into pieces, 15 minutes at most); a run that has not finished is ended when you close the panel or recognize again, and no console window pops up. At most 32 MiB is accepted from each output stream, and output that cannot be understood only makes that one recognition fail. The temporary image handed to them is deleted as soon as recognition is done, and anything left over when a previous run was killed is cleaned up by the next recognition after 24 hours. On Windows, `Windows.Media.Ocr` runs directly in-process on a dedicated worker thread with the same time limit and cancellation, writing no temporary files and starting no PowerShell process.

**Pinned images** also live in a separate process (the same executable with a hidden argument, not a command meant to be typed by hand): the images are passed in through standard input, and the data begins with a declaration of the count and the size of each image. Anything over the limits (about 67 million pixels per image, 32 images at a time, about 134 million pixels in total at a time) is refused before it is handed over, and received data that does not match the declaration only makes that one pin fail. The side that starts it waits at most 10 seconds to hear “ready”, and if the process did not start, it passes on what that process left on its error output. Each pin is its own process, so when one fails it does not take the viewer window and the other pins down with it; when you quit the viewer window, a pin that is still being handed over is waited for until the handover finishes.

## Documentation matches the program

The command table, the command-line help and the settings table in the usage reference are generated by the program and checked by tests. If the program changes and the documentation does not, the tests fail.

<!-- translated-from: baedba684e15 -->
