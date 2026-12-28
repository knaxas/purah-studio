# Pictures and sounds

You don't need extra programs for this. Open a picture or a sound in the Game files tab and you can look at it, listen to it and replace it.

## Replace a picture

1. Search for a `.txtg` file, or a `.bntx` file for menu pictures.
2. Click it. You see the picture. Files with several pictures have a list above it.
3. Click **As PNG …** and save it.
4. Edit the PNG in Paint, GIMP, Photoshop or whatever you like.
5. Click **Replace …** and choose your file, or drag it onto the picture. JPG, WebP, BMP and TGA work too.
6. Save with Ctrl+S and press F5.

{{do files:TexToGo/Armor_1076 | Show me some pictures}}

> tip: Your picture is scaled to the size of the original. Tick **Use the size of the picture** to keep its own size. Pictures twice as big need four times the memory, so don't overdo it.

## Add a picture to a menu

Menu pictures share one `.bntx` file. Type a **New name**, click **Add copy**, then replace the copy with your own picture. A menu shows it once its `.bflyt` file uses that name.

## Replace a sound

1. Search for a `.bwav` file, or a `.bars.zs` file with many short sounds.
2. Click **Play** to find the one you want.
3. Click **Replace …** and choose a WAV, MP3, OGG, FLAC, M4A or AIFF file.
4. Save and press F5.

{{do files:Sound/Resource/Stream | Show me some sounds}}

Some short sounds only have their beginning in the `.bars.zs` file, the rest is in `Sound/Resource/Stream`. The editor tells you when that's the case.

## Fonts and videos

Fonts (`.bfotf`, `.bfttf`) can be replaced with a normal OTF or TTF file. Videos can be replaced with a `.webm` file. For others like `.mp4` you need the free program ffmpeg, the editor then converts them.

## 3D models

They have their own page: {{link worldmap}}.
