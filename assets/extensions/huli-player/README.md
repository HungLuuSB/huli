# Huli player

An extension for [Huli](https://github.com/HungLuuSB/huli) that controls the music on your computer, and plays your own files.

- Shows what plays, with pause, next, back, the place in the song and the volume
- Works with every player that the desktop knows over MPRIS, such as a browser with YouTube Music, or Spotify
- Plays the files in your music folder with [mpv](https://mpv.io). Write another folder into the search and press Enter to change it
- `/play rain`, `/pause` and `/next` work from the message box

It has no login and asks for no password. You stay signed in where the music plays.

It comes with Huli. Turn it on in the settings, on the "extensions" page. It needs Linux with systemd and Python 3, and mpv for
your own files.
