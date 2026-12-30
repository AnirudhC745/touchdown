---
name: video-editing
description: Cut, join and caption videos, and add speech or music, with ffmpeg on this computer
---
# Edit a video with ffmpeg

Work on what the user asks for: $ARGUMENTS

Rules
- Never write over a file. Put all results in a new folder of their own. It is `edit` below. If step 1 says that it is there already, take `edit-2` or the next free name, and use that name in every command and for every file you write.
- Keep `-n`. If the file exists, ffmpeg then says "already exists" and makes nothing, but it does not count as an error, so look for these words. To do a step again, give the new file another name, such as `part1b.mp4`.
- Look at the file first (step 1). Do not guess its length, size or whether it has sound.
- Say in one line what you will cut or add before a long job. Encoding can take minutes: give the shell call a longer timeout.
- `create_media` makes speech, music, pictures and short clips, and turns speech into text. It costs money and needs a TensorFactory key. If you do not have that tool, there is no key: say so once, tell the user that `touchdown login tensorfactory` adds one, and go on with what works without it. That is cutting, joining, captions from words the user gives you, and sound files the user has.
- Check each result with step 9 before you say it is done.

The names below are examples. Put your own files and times in.

## 1. Look

```sh
mkdir edit
ffprobe -v error -show_entries format=duration:stream=codec_type,codec_name,width,height,r_frame_rate -of default=nw=1 talk.mp4
```

## 2. Cut

This cuts exactly, also between key frames. Times are seconds or `00:01:02.5`.

```sh
ffmpeg -n -v error -ss 1 -to 5 -i talk.mp4 -c:v libx264 -crf 18 -preset fast -pix_fmt yuv420p -c:a aac -b:a 192k edit/part1.mp4
```

To take a piece out of the middle, cut what comes before and after it, then join the two.

## 3. Join

Clips may differ in size, speed and sound, so bring them to the same form first. Do this for each clip:

```sh
ffmpeg -n -v error -i edit/part1.mp4 -vf "scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:-1:-1,setsar=1,fps=30" -c:v libx264 -crf 18 -preset fast -pix_fmt yuv420p -c:a aac -ar 48000 -ac 2 edit/same1.mp4
```

A clip without sound needs a silent track, or the join fails:

```sh
ffmpeg -n -v error -i silent.mp4 -f lavfi -i anullsrc=r=48000:cl=stereo -map 0:v -map 1:a -shortest -vf "scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:-1:-1,setsar=1,fps=30" -c:v libx264 -crf 18 -preset fast -pix_fmt yuv420p -c:a aac -ar 48000 -ac 2 edit/same2.mp4
```

Then join them. `n` is the number of clips:

```sh
ffmpeg -n -v error -i edit/same1.mp4 -i edit/same2.mp4 -filter_complex "[0:v][0:a][1:v][1:a]concat=n=2:v=1:a=1[v][a]" -map "[v]" -map "[a]" -c:v libx264 -crf 18 -preset fast -pix_fmt yuv420p -c:a aac -b:a 192k edit/joined.mp4
```

## 4. Find out when somebody speaks

A transcript has no times, so find the pauses:

```sh
ffmpeg -hide_banner -nostats -i talk.mp4 -vn -af silencedetect=noise=-35dB:d=0.5 -f null - 2>&1 | grep silence_
```

Speech is what lies between a `silence_end` and the next `silence_start`. If it finds nothing, try `-25dB`.

## 5. Write the captions

Take each piece of speech out:

```sh
ffmpeg -n -v error -ss 0 -to 2 -i talk.mp4 -vn -ac 1 -ar 16000 -b:a 64k edit/say1.mp3
```

Call `create_media` with kind `transcript` and `input` `edit/say1.mp3`. Each call costs a little, so join pieces that are shorter than two seconds with the next one. Then write `edit/captions.srt`:

```
1
00:00:00,000 --> 00:00:02,000
The words of the first piece
```

- The start and end of a piece are known. If its text is long, split it into captions of at most two lines of 42 letters and share the time out by the number of words. Tell the user that times inside a piece are estimates.
- Never invent words. Leave out what the transcript does not say.

## 6. Put the captions in

Some builds of ffmpeg cannot draw text. This prints a line if yours can:

```sh
ffmpeg -hide_banner -filters 2>/dev/null | grep " subtitles " || echo "no subtitles filter"
```

If it can, draw them into the picture:

```sh
ffmpeg -n -v error -i talk.mp4 -vf "subtitles=edit/captions.srt:force_style='FontSize=20,Outline=2,MarginV=30'" -c:v libx264 -crf 18 -preset fast -pix_fmt yuv420p -c:a copy edit/captioned.mp4
```

If not, or if the user wants to switch them on and off, add them as a track:

```sh
ffmpeg -n -v error -i talk.mp4 -i edit/captions.srt -map 0:v -map "0:a?" -map 1 -c copy -c:s mov_text edit/with-track.mp4
```

## 7. Add a voice

Make it with `create_media`, kind `speech`. The words cost money, so agree on them first. Use the file name that it returns. To replace the sound, with the voice starting after half a second:

```sh
ffmpeg -n -v error -i talk.mp4 -i voice.wav -filter_complex "[1:a]aresample=48000,adelay=500:all=1,apad[a]" -map 0:v -map "[a]" -shortest -c:v copy -c:a aac -b:a 192k edit/voiced.mp4
```

If the voice is longer than the picture, `-shortest` cuts it off. Compare both lengths with step 1 first.

## 8. Add music

Make it with `create_media`, kind `music`, or use a file of the user. Ask where a file is from if the video will be published: most songs may not be used. The music repeats if it is too short, and gets quieter while somebody speaks:

```sh
ffmpeg -n -v error -i talk.mp4 -stream_loop -1 -i music.mp3 -filter_complex "[0:a]aresample=48000,asplit=2[say][key];[1:a]aresample=48000,volume=0.35[m];[m][key]sidechaincompress=threshold=0.03:ratio=8:attack=20:release=400[low];[say][low]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.9[a]" -map 0:v -map "[a]" -c:v copy -c:a aac -b:a 192k edit/music.mp4
```

For a video without sound:

```sh
ffmpeg -n -v error -i silent.mp4 -stream_loop -1 -i music.mp3 -map 0:v -map 1:a -shortest -c:v copy -c:a aac -b:a 192k edit/only-music.mp4
```

## 9. Check

```sh
ffmpeg -v error -i edit/music.mp4 -f null - && ffprobe -v error -show_entries format=duration:stream=codec_type,width,height -of default=nw=1 edit/music.mp4
ffmpeg -n -v error -ss 1 -i edit/captioned.mp4 -frames:v 1 edit/look.png
```

The first line prints an error if the file is broken. Compare the length with what you expect. Open the picture with `read_file` to see the captions. Then say which file is ready, how long it is, and what you could not check, such as how it sounds.
