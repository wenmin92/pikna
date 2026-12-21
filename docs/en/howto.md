# How to…

This page is organized by “what I want to do”. Each item gives the shortest way first, and then points to a more detailed explanation in the [usage reference](usage.md). If you are not yet familiar with the basic controls, read the [quick start](quickstart.md) first.

- [Viewing and finding pictures](#viewing-and-finding-pictures)
    - [Browse a whole folder or archive](#browse-a-whole-folder-or-archive)
    - [Find one picture among many](#find-one-picture-among-many)
    - [Zoom in on details, then go back to the original size](#zoom-in-on-details-then-go-back-to-the-original-size)
    - [Compare two pictures to see what differs](#compare-two-pictures-to-see-what-differs)
    - [Play a slideshow](#play-a-slideshow)
    - [Clear out unwanted pictures as you look](#clear-out-unwanted-pictures-as-you-look)
    - [Sort by date taken](#sort-by-date-taken)
- [Converting formats and shrinking files](#converting-formats-and-shrinking-files)
    - [Convert a whole folder to another format](#convert-a-whole-folder-to-another-format)
    - [Shrink a picture to under a given size](#shrink-a-picture-to-under-a-given-size)
    - [Rotate a JPEG without losing quality](#rotate-a-jpeg-without-losing-quality)
    - [Save every page of a PDF as pictures](#save-every-page-of-a-pdf-as-pictures)
    - [Save every frame of an animation as separate pictures](#save-every-frame-of-an-animation-as-separate-pictures)
- [Organizing files](#organizing-files)
    - [Rename all the pictures in a folder in bulk](#rename-all-the-pictures-in-a-folder-in-bulk)
    - [Copy the path, copy the file, find it in the file manager](#copy-the-path-copy-the-file-find-it-in-the-file-manager)
- [Simple retouching](#simple-retouching)
    - [Straighten a tilted photo, crop away the extra edge](#straighten-a-tilted-photo-crop-away-the-extra-edge)
    - [Adjust brightness, turn it black and white, and compare with the original](#adjust-brightness-turn-it-black-and-white-and-compare-with-the-original)
    - [Get the color of a point in the picture](#get-the-color-of-a-point-in-the-picture)
- [Text and pinning](#text-and-pinning)
    - [Recognize the text in an image](#recognize-the-text-in-an-image)
    - [Pin an image on the screen](#pin-an-image-on-the-screen)
- [Make it yours](#make-it-yours)
    - [Set it as the default image viewer](#set-it-as-the-default-image-viewer)
    - [Change the shortcuts](#change-the-shortcuts)
    - [Change the interface language](#change-the-interface-language)
    - [Keep it to a single window](#keep-it-to-a-single-window)
    - [Carry it on a USB stick](#carry-it-on-a-usb-stick)
    - [Process in bulk from scripts](#process-in-bulk-from-scripts)

## Viewing and finding pictures

### Browse a whole folder or archive

Open any one picture, and the other pictures in the same folder (not including subfolders) join the same list automatically: `←` `→` page through them, and the list wraps around. Archives (ZIP, RAR, 7z, TAR and so on) work the same way: drag an archive onto the window and you can page through the pictures inside just as in a folder.

To carry on with a sibling folder: `Ctrl+PgDn` jumps to the next folder and `Ctrl+PgUp` goes back to the previous one; folders with no pictures are skipped.

For more, see the [usage reference: opening images, folders and archives](usage.md#1-opening-images-folders-and-archives).

### Find one picture among many

- **You remember a few letters of the name**: press `G` to open the file list and type a few letters, and the list immediately shrinks to the pictures whose names contain them (case does not matter, and several words separated by spaces mean all of them must be present). Press `Enter` to jump there. Typing `#12` jumps straight to the 12th picture.
- **You want to see them all at a glance**: press `Shift+G` to open the gallery, a wall of thumbnails that fills the whole window; the arrow keys move, `Enter` opens, and `Esc` goes back to viewing. If you only want the thumbnail strip along the bottom of the window, press `Shift+T`.
- **Look in a different order**: in the right-click menu, “Navigation → Sort” sorts by name, date modified, size, extension, date created or date taken, and you can also reverse the order or shuffle. Your choice is remembered and applies the next time you start.

### Zoom in on details, then go back to the original size

- The wheel zooms in and out, centered on the pointer.
- `1` returns to 100%, and `F` (or a click of the middle button) fits the picture to the window.
- Hold `Ctrl` and drag a box on the picture with the left button to zoom to the area inside the box.
- When the picture is bigger than the window, hold the right button and drag to scroll it; or move the pointer to the top-right corner of the window and drag in the navigator that pops up to jump around quickly.

### Compare two pictures to see what differs

1. On the first picture, press `Shift+D` to make it the “compare reference”.
2. Page to another picture and press `D`. Each press cycles through this picture, the reference picture, a left/right split (the middle line can be dragged) and the difference (a pixel-by-pixel subtraction, so anything that differs shows up at once).
3. The compare reference stays while you page. “Image → Compare reference” in the right-click menu can also pick a file to compare with directly, or clear the reference.

Comparing an edited picture with its original is also `D`. For more, see the [usage reference: compare reference and difference](usage.md#compare-reference-and-difference-shiftd).

### Play a slideshow

Press `F5`. How many seconds each picture stays, whether it goes back to the first one at the end, and whether it goes fullscreen by itself are decided by the settings `slideshow.interval` (3 seconds by default), `slideshow.loop` and `slideshow.fullscreen`. In a terminal, `pikna --slideshow folder` starts playing at once; the folder needs at least two pictures.

### Clear out unwanted pictures as you look

- While viewing, press `Delete` and the current picture goes to the Recycle Bin (the Trash on macOS and Linux); it is not deleted outright, so to get it back, restore it from there.
- When there are many pictures, press `Shift+G` to enter the gallery, select a cell with the arrow keys and press `Delete`. The cursor lands on the next picture, so you can keep going.

### Sort by date taken

In the right-click menu, choose “Navigation → Sort”, then “Date taken”. The date comes from the capture time in the photo’s EXIF; pictures without EXIF always go last, in either direction. The dates have to be read one picture at a time, so Pikna first sorts by date modified to get an order on screen, then sorts again once the reading is done; if it takes long, the info bar reports the progress. Pictures inside an archive can only be sorted by name.

## Converting formats and shrinking files

### Convert a whole folder to another format

**In the window**: press `T`, choose the output format, the quality, whether to shrink large pictures, whether to keep metadata, what to do when a name already exists, and where to put the output, then click “Convert”. The conversion runs in the background and can be canceled at any time.

**In a terminal**:

```text
pikna convert album\ -o small\ -f jpg -q 85
pikna convert album\ -o small\ --fit 1920 -f jpg --strip
```

The second command shrinks every picture so that its longest side is at most 1920 pixels (small pictures are not enlarged) and leaves out the metadata, such as EXIF and the color profile. When no output location is given, the converted files are put next to the originals, existing files are never overwritten, and a name that already exists gets `(2)` added. When the output format is “Original format”, formats that Pikna cannot write, such as HEIC, camera raw files, SVG and PDF, are saved as PNG instead. For more, see the usage reference on [saving and converting](usage.md#5-saving-and-converting) and on [the command line](usage.md#8-command-line).

### Shrink a picture to under a given size

Press `Ctrl+S`, choose JPG as the format, and type a number into “Size limit”. Pikna finds the highest quality that stays under it, the panel shows the compressed file size live, and you can check “Preview the compressed picture” to see the effect directly. On the command line:

```text
pikna convert big.png -o small.jpg --max-size 200k
```

If the quality has to go all the way to the lowest and the result is still over the size limit, Pikna tells you.

### Rotate a JPEG without losing quality

After rotating or flipping with `L`, `R`, `H` or `V`, press `Ctrl+S` to save as JPEG. As long as the picture has only been rotated or flipped (or only had its caption changed), the panel offers “Lossless save (no recompression)”. Check it and the picture quality does not suffer at all, and the EXIF is kept as it was. To change the original file directly, use `Ctrl+Alt+S` (overwrite file); the old file goes to the Recycle Bin first.

Resizing, cropping, perspective correction and filters change pixel values, after which the picture can only be recompressed.

### Save every page of a PDF as pictures

```text
pikna convert report.pdf -o pages\ --page all -f png
```

Each page becomes one file, named “document name-page number”, with the page number padded with zeros (`report-08.png`). `--page 3` converts only page 3, `2-5` is page 2 to page 5, and `4-` is page 4 to the end. In the window, press `T` to open the batch convert panel, which has a “Pages” box that takes the same notation. When no page is given, only the first page is converted.

### Save every frame of an animation as separate pictures

In the right-click menu, choose “Image → Export all frames…”, pick a folder first, and Pikna creates a “name-frames” folder inside it and saves every frame as a PNG. On the command line it is `pikna frames animation.gif`. When a folder of that name already exists, the new one is called “name-frames (2)”, and nothing is overwritten.

## Organizing files

### Rename all the pictures in a folder in bulk

Press `Shift+F2`. Write the new name as a template, for example `trip-{n}` (`{n}` is the sequence number, `001`, `002`… by default; `{date}`, `{time}`, `{folder}` and `{name}` can also be used), or first find and replace a piece of the original name, then adjust the case of the extension. Every time you change an option, the list below redraws its preview; names that collide or are not allowed are marked on the spot, and “Rename” only works when everything is fine, so a rename is never left half-finished. After renaming, open the panel again and click “Undo last rename” to change everything back.

On the command line: `pikna rename photos\ --pattern "trip-{n}" --dry-run`; `--dry-run` only previews and does not touch any file. For more, see the [usage reference: batch rename](usage.md#batch-rename-shiftf2).

### Copy the path, copy the file, find it in the file manager

- `Ctrl+L`: puts the file’s full path on the clipboard as text, ready to paste into a chat or a terminal. The other way around, if you copied a path somewhere else, press `Ctrl+V` in Pikna to open it.
- `Ctrl+Shift+C`: copies the file itself, so pasting in the file manager makes a copy of the file. `Ctrl+C` copies the image.
- “File → Show in the file manager” in the right-click menu: opens the file manager with the file selected.

## Simple retouching

Editing changes only the picture in memory. The original file stays untouched until you save as or overwrite it. You can press `Ctrl+Z` to undo at any time.

### Straighten a tilted photo, crop away the extra edge

- Press `Shift+R` to open the panel for rotating by any angle. You do not have to guess the angle: while the panel is open, hold the left button and drag a line on the picture along something that should be horizontal or vertical (the horizon, a door frame, the edge of a building), and when you let go, the picture is rotated until that line is exactly horizontal or vertical.
- Press `C` to crop: drag out the area on the picture or type numbers into the panel; you can also fix the aspect ratio.
- For a tilted building, document or whiteboard: in the right-click menu choose “Edit → Rotate → Perspective correction…” and drag the four corners on the picture to where they should be.

### Adjust brightness, turn it black and white, and compare with the original

Press `A` to adjust brightness, contrast, gamma, saturation and hue. Black and white, sepia and invert are in the right-click menu under “Edit → Color”. Every panel with parameters previews live on the picture; “Apply” creates one edit step, and “Cancel” leaves nothing behind.

When you are done, press `D` to cycle through the edited picture, the original, the left/right split and the difference. Press `Tab` to enter the edit view: the toolbar for editing sits at the top of the window and the parameter panels sit on the right, and neither covers the picture.

### Get the color of a point in the picture

Press `K`. Wherever the pointer goes, the info bar shows that point’s position and color; click once to copy it to the clipboard. Which notation gets copied (hexadecimal, RGB, HSL, HSV or CMYK) is chosen in the setting `view.pick_format`.

## Text and pinning

### Recognize the text in an image

Press `Ctrl+Shift+T` (`Cmd+Shift+T` on macOS). Every line that was recognized is boxed on the picture. You can select text the way you do in a document, by dragging, double-click for a word and triple-click for a whole line, and then copy it or save it as a text file. Recognition happens on this machine and uses no network.

Before the first use, please make sure the system has a recognition engine: on Windows you need the “Optical character recognition” feature for the language you want to recognize, on Linux you need tesseract, and on macOS nothing needs installing. For how to install them, see the [installation guide: what text recognition needs](install.md#what-text-recognition-ocr-needs). On the command line it is `pikna ocr screenshot.png`, and `pikna ocr --list-languages` lists the languages that can be recognized right now.

The result will not be perfect, so please glance over it before you copy it. Clear pictures with strong contrast and text that is not too small are recognized accurately; busy backgrounds, tiny text, handwriting and decorative fonts come out poorly.

### Pin an image on the screen

Press `F3` and the picture in front of you becomes a small borderless window that floats above other windows and stays wherever you drag it. While you are cropping, what gets pinned is the boxed area. Take a screenshot with another screenshot tool so that it lands on the clipboard, then press `Shift+F3` to pin it.

Once it is pinned: the wheel zooms, `Ctrl`+wheel changes the opacity, the middle button resets, `M` shrinks it to a thumbnail, and a double-click or `Esc` closes it. Pikna does not take screenshots itself. On the command line it is `pikna pin image.png`. For the limits of pinning on Linux, see [Known limitations: pinning](limitations.md#pin-image).

## Make it yours

### Set it as the default image viewer

The easiest way is to run `pikna register` in a terminal, or to choose “More → Set as default viewer” in the right-click menu. It only changes the current user’s settings and needs no administrator rights. The extra step differs from system to system (on Windows you click once in the system settings, on macOS you choose in the Finder); see the [installation guide: set it as the default image viewer](install.md#set-it-as-the-default-image-viewer).

### Change the shortcuts

Press `Ctrl+,` to open the settings window, go to the “Shortcuts” page, select a command, click “Capture”, and press the key you want to bind. If you do not want to use the settings window, the command line works too:

```text
pikna config set keys.Ctrl+G grayscale
pikna config unset keys.Ctrl+G
```

`pikna keys` lists the keys and mouse actions that every command is bound to right now. For the notation, see the [usage reference: how keys and the mouse are written](usage.md#how-to-write-keys-and-mouse-bindings).

### Change the interface language

Use the setting `ui.language`: `zh` is Chinese and `en` is English, and a change takes effect at once; `auto` (including when it is unset) uses a valid `PIKNA_LANG` first and otherwise follows the system’s language. In other words, setting `PIKNA_LANG` to `zh` or `en` overrides the system language but not a language fixed in the setting. On Windows, the few messages printed by the `pikna.com` launcher itself do not read the configuration and still follow `PIKNA_LANG` and then the system language; everything displayed or printed by `pikna.exe` follows the order above.

### Keep it to a single window

Set the setting `single_instance` to `true`: when you start Pikna again, the file is handed to the window that is already open (this takes effect from the next start). To open another window anyway, press `Ctrl+N`, or add `--new-window` on the command line.

### Carry it on a USB stick

Put a `pikna.toml` next to the executable and Pikna uses it as its configuration file, keeps its state in `pikna-state.toml` next to it, and no longer touches the system’s configuration folder. Copy the whole folder and you are done. For more, see the [usage reference: where the configuration files are](usage.md#where-the-configuration-file-is).

### Process in bulk from scripts

Without a subcommand, `pikna` opens a window to view pictures; with a subcommand it opens no window, does its work in the terminal and exits. The common ones are:

| What you want to do | Command |
| --- | --- |
| Convert formats, resizing or editing on the way | `pikna convert` |
| Rename in bulk | `pikna rename` |
| Export every frame of an animation | `pikna frames` |
| Recognize the text in a picture | `pikna ocr` |
| Pin a picture on the screen | `pikna pin` |
| Look at or change settings | `pikna config` |

Run `pikna --help` to see every option of every subcommand, or read the [usage reference: the command line](usage.md#8-command-line). On Windows, for the terminal to wait for a command to finish, `pikna.com` has to be in the same folder as `pikna.exe`; see [Known limitations: terminals and scripts](limitations.md#terminals-and-scripts-windows).

## Cannot find what you want to do

- Look in the [usage reference](usage.md), which is divided into fourteen sections by feature.
- If you ran into a problem, see [Troubleshooting](troubleshooting.md).
- If it is not there either, please tell us in [Issues](https://github.com/wenmin92/pikna/issues/new/choose) what you wanted to do. We will add it to the documentation, or tell you honestly that Pikna cannot do it yet.

<!-- translated-from: 77dcfe072c2a -->
