# Quick start

This page walks you through the most common things to do: open, page through, zoom, pick, edit, convert, and change settings. Each part ends with a link to the more detailed [usage reference](../usage.md), which is still in Chinese only.

Not installed yet? Read the [installation guide](install.md) first.

The screenshots on this page show the Chinese interface for now. The layout is the same in English; only the words differ.

## 1. Open an image

Pick any of these:

- If you have already [set Pikna as the default image viewer](install.md#set-it-as-the-default-image-viewer): double-click a picture in the file manager.
- In a terminal: `pikna photo.jpg`. The path can also be a folder or an archive.
- Start Pikna first (with no arguments it is an empty window), then drag files, folders or archives onto the window, or press `O` to choose.
- If the clipboard holds an image (a screenshot, or “Copy image” on a web page): press `Ctrl+V`.

When you open one picture, the other pictures in the same folder join the same list, so you can page through them.

![The window after opening an image: the whole window is the picture, with no title bar and no permanent toolbar](../images/viewer.jpg)

For more, see the [usage reference: opening images, folders and archives (Chinese)](../usage.md#1-打开图像文件夹与压缩包).

## 2. Page, zoom and move

Pikna gives the whole window to the picture, so almost everything is done with the mouse and keyboard shortcuts:

| What you want to do | How |
| --- | --- |
| Previous / next image | `←` `→`, or `PgUp` `PgDn`, or the mouse’s back and forward buttons |
| First / last image | `Home` / `End` |
| Previous / next folder (a sibling folder, skipping those with no pictures) | `Ctrl+PgUp` / `Ctrl+PgDn` |
| Open another window, so each side looks at its own picture | `Ctrl+N` |
| Zoom in / out | The wheel (centered on the pointer), or `+` `-` |
| Fit to window / actual size | `F`, or a click of the middle button; `1` goes straight back to 100% |
| Move the window | Hold the left button and drag |
| Scroll the image (when it is bigger than the window) | **Hold the right button and drag** |
| Open the menu | A single right click: the most common commands are at the top, the rest are grouped into submenus by purpose, with their shortcuts written next to them |
| Fullscreen / slideshow | `Enter` or `F11` / `F5` |
| Quit | `Esc`, or double-click |

The toolbar is hidden most of the time; move the pointer to the top edge of the window and it comes out. When the picture is bigger than the window, move the pointer to the window’s top-right corner and a small navigator pops up; drag in it to jump around quickly.

For more, see the [usage reference: viewing (Chinese)](../usage.md#2-看图).

## 3. Many pictures: the thumbnail strip and the gallery

When a folder holds many pictures and paging through them is too slow, or you want to see them all at a glance, let the thumbnails help:

- **Thumbnail strip**: press `Shift+T` and a row of thumbnails appears along the bottom of the window. The one you are looking at has a bright frame; click any thumbnail to go there, and scroll the wheel over the strip to page. The strip does not cover the picture: the window is the picture plus the strip, so the picture stays where it is on the screen when you turn the strip on or off.

  ![The thumbnail strip: a row of thumbnails under the picture, with the one being viewed in a bright frame](../images/en/strip.jpg)

- **Gallery**: press `Shift+G` and the whole window becomes a wall of thumbnails, each with its file name below it. The bottom bar shows the selected picture’s name, pixel size, file size and modified time, and its position in the list. The arrow keys move the selected cell, `Enter` or a click opens it, and `Esc` goes back to viewing. Hold `Ctrl` (`Cmd` on macOS) and scroll the wheel, or press `+` `-`, to make the thumbnails larger or smaller.

![The gallery: the whole window is a wall of thumbnails, the selected cell has a bright frame, and the bottom bar shows its name, pixel size, file size, modified time and position](../images/en/gallery.jpg)

If you already know the name and only want to go to one picture, press `G`, type a few letters of the name to filter, and press `Enter` to jump there; `#12` jumps straight to the 12th picture.

Thumbnails are made in the background, so the interface never stalls; cells that are not ready yet stay empty for a moment. To have the thumbnail strip open from the start, or to change the thumbnail size, use the settings (`ui.strip`, `ui.strip_size`, `ui.gallery_size`). On the command line, `pikna --gallery folder` starts straight in the gallery. The gallery is for picking; it is not a photo library or an album manager. Select a cell and press `Delete` and that picture goes to the Recycle Bin (on macOS, the Trash), and the cursor lands on the next one so you can keep picking. Right-clicking a cell also offers Properties and Copy path. Commands that have to work on the picture itself, such as edit, save and rename, are grayed out; press `Enter` to open the picture first. For more, see the [usage reference: opening images, folders and archives (Chinese)](../usage.md#1-打开图像文件夹与压缩包).

## 4. Not sure what to do? Press F1

Press `F1` (or `?`) and a list floats up at the top-left of the picture: the mouse first, then the keyboard shortcuts, grouped by purpose. The list follows the keys that are in effect right now, so it changes when you rebind keys.

The first time you start with a picture, it pops up once by itself. Close it with `Esc` or by pressing `F1` again.

![The controls page: all mouse actions and shortcuts, listed at the top-left](../images/en/guide.jpg)

If you know what you want to do but cannot remember the key, or which menu it is in: press `Ctrl+Shift+P` to open the command palette (`Cmd+Shift+P` on macOS), type a few letters, such as “rotate”, “save” or “crop”, and the list shrinks to the commands that match; press `Enter` to run one. Each row shows its shortcut on the right, so after a few uses you will not need the palette any more. For more, see the [usage reference: viewing (Chinese)](../usage.md#2-看图).

![The command palette: typing rot leaves three rotate commands, each with its shortcut on the right](../images/en/palette.jpg)

## 5. See the details

Press `E` to open the details panel: the file, the color histogram, camera and shooting parameters, the color profile, and any text embedded in the file. Press `I` to keep the file name, position in the list, format, size and zoom level on show at the bottom-left of the window.

![The details panel: file, histogram, camera and shooting parameters](../images/en/info.jpg)

To find out what color a point in the picture is, press `K` to pick a color. Wherever the pointer goes, the info bar shows that point’s position and color, in five notations (hexadecimal, RGB, HSL, HSV and CMYK). Click once to copy it to the clipboard; which notation gets copied is chosen in the settings. Press `X` to see only one of the red, green and blue channels (press it again to return to color), which makes noise, color casts and blown highlights easy to spot.

For more, see the [usage reference: details (Chinese)](../usage.md#3-详细信息).

## 6. Simple editing and saving

Editing changes only the picture in memory. The original file stays untouched until you save.

| What you want to do | How |
| --- | --- |
| Rotate / flip | `L` left, `R` right, `H` flip horizontally, `V` flip vertically; `Shift+R` rotate by any angle (to straighten a tilted photo) |
| Crop | `C`, then drag out the area on the picture |
| Resize | `Ctrl+R` |
| Adjust color | `A`: brightness, contrast, gamma, saturation, hue |
| Blur / sharpen | `B` / `S` |
| Undo / redo | `Ctrl+Z` / `Ctrl+Y` |
| Save as | `Ctrl+S`: pick the format and options first; the panel works out the compressed file size live |

Every tool with parameters looks the same: a panel pops up, the picture previews live while you adjust, “Apply” creates one edit step, and “Cancel” leaves nothing behind. When a JPEG has only been rotated or flipped, you can use “Lossless save (no recompression)”, and the picture quality does not suffer at all.

If you would rather not hunt for commands in the right-click menu, press `Tab` to enter the **edit view**. A toolbar for editing appears at the top (Undo, Redo, Compare, Rotate, Crop, Resize, Canvas, Color, Filters, Save as), and a status bar appears at the bottom (whether anything has changed, and how many steps can be undone). The parameter panels are pinned in a column on the right. None of them covers the picture, and the picture does not move on the screen when you go in and out.

![The edit view: the toolbar for editing at the top, a column of parameter panels on the right, and the status bar at the bottom](../images/en/edit-view.jpg)

After a picture has been changed, press `D` to cycle through the edited picture, the original, a left/right split (the original on the left, the edited one on the right, with a middle line you can drag) and the difference (a point-by-point subtraction, so anything that differs shows up at once). Press `Tab` or `Esc` again to go back to viewing.

![Split compare: the original on the left, the black-and-white version on the right, and “Compare: split” on the right of the status bar](../images/en/edit-compare.jpg)

You can compare even without editing: on one picture, press `Shift+D` to make it the **compare reference**, page to another picture and press `D` to compare against it. The reference stays while you page. (“Image → Compare reference” in the right-click menu can also pick a file to compare with directly, or clear the reference.) For more, see the [usage reference: compare reference and difference (Chinese)](../usage.md#对比参照与差异shiftd).

For more, see the usage reference on [editing (Chinese)](../usage.md#4-编辑) and on [saving and converting (Chinese)](../usage.md#5-保存与转换).

## 7. Batch convert and batch rename

Press `T` to convert all the pictures in the current folder to another format. The output format, the quality, whether to shrink large pictures, whether to keep EXIF, what to do when a name already exists, and where to put the output are all chosen in the panel. It runs in the background and you can cancel at any time.

![The batch convert panel](../images/en/convert.jpg)

The same ability is on the command line:

```text
pikna convert photo.png -o photo.jpg -q 85
pikna convert album\ -o small\ --fit 1920 -f jpg --strip
pikna convert report.pdf -o pages\ --page all -f png
```

For more, see the [usage reference: the command line (Chinese)](../usage.md#8-命令行).

To rename a whole folder, press `Shift+F2` to open batch rename. Write the new name as a template, for example `trip-{n}` (`{n}` is the sequence number, `001`, `002`… by default; `{date}`, `{time}`, `{folder}` and `{name}` are also available), or first find and replace a piece of the original name, then adjust the case of the extension. Every time you change a box, the list below redraws its preview; names that collide or are not allowed are marked on the spot, and “Rename” only works when everything is fine, so a rename is never left half done. After renaming, open the panel again and press “Undo last rename” to change everything back. On the command line it is `pikna rename photos\ --pattern "trip-{n}" --dry-run` (`--dry-run` only previews and changes nothing). For more, see the [usage reference: batch rename (Chinese)](../usage.md#批量重命名shiftf2).

## 8. Recognize text, and pin an image

- **Recognize text**: press `Ctrl+Shift+T` to find the text in a picture. Every line is boxed on the picture, and you select text the way you do in a document, by dragging (double-click selects a word, triple-click a whole line), then copy it or save it as a text file. It runs on this machine and uses what the system already has. On Windows you first need the OCR feature for the language installed ([how](install.md#what-text-recognition-ocr-needs)). On the command line it is `pikna ocr screenshot.png`.
- **Pin an image**: press `F3` to pin the picture you are looking at above all other windows; it stays wherever you drag it. While you are cropping, what gets pinned is the boxed area; `Shift+F3` pins the screenshot on the clipboard. Once it is pinned, the wheel zooms, `Ctrl`+wheel changes the opacity, the middle button resets, `M` shrinks it to a thumbnail, and a double-click or `Esc` closes it. On the command line it is `pikna pin image.png`.

For more, see the usage reference on [recognizing text (Chinese)](../usage.md#识别文字ctrlshiftt) and on [pinning (Chinese)](../usage.md#贴图f3).

## 9. Change settings to suit you

Press `Ctrl+,` (or choose “Settings…” in the right-click menu) to open the settings window. It is a separate window: you can drag it outside the main window and resize it. The navigation tree on the left has three pages, General, Shortcuts and External tools (and on Windows also “Default app”); under General and Shortcuts, the settings are divided into groups by purpose, and clicking a group shows only that group. The search box at the top covers the whole window: type a few letters and names, descriptions, current values and bound keys are all searched, and every node in the tree shows on its right how many items matched. On the Shortcuts page, select a command, click “Capture”, and press the key you want to bind.

![The Shortcuts page of the settings window: ctrl typed in the search box, and every page and group in the navigation tree shows how many items matched](../images/en/settings.jpg)

There are three ways to change settings, and they all edit the same configuration file: clicking in the settings window, the command line `pikna config set …`, or editing the file in a text editor. Every key, every mouse action and the wheel can be rebound.

For more, see the [usage reference: settings (Chinese)](../usage.md#9-设置).

## 10. What next

- To set Pikna as the default image viewer: the [installation guide](install.md#set-it-as-the-default-image-viewer).
- To get one specific thing done, such as converting formats, shrinking a file or renaming in bulk: [How to…](howto.md).
- To learn about every feature: the [usage reference (Chinese)](../usage.md). For a table of contents of all the documentation: the [documentation home](README.md).
- If you care about privacy: [Privacy and security](privacy.md).
- If something goes wrong: read [Troubleshooting](troubleshooting.md) and the [FAQ (Chinese)](../usage.md#14-常见问题) first. If they have no answer, ask in the [discussions](https://github.com/wenmin92/pikna/discussions) or open an [Issue](https://github.com/wenmin92/pikna/issues/new/choose).

<!-- translated-from: 382e32cabe18 -->
