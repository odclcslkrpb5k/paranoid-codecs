# paranoid-reel

Which frames of a film a picture is made of, which decoded ones to keep, and how threads share the work at several at once: the part of
seeking and playing that is the same for all codecs of films. No `unsafe` code, no panic sites, no dependencies; it never sees a sample. `paranoid-av1`,
`paranoid-mpeg2`, `paranoid-h264`, `paranoid-hevc` and others use it.

```rust
let plan = reel.plan(&film, wanted, (&mut work, limits.max_work))?;   // film: what each frame is made of, from headers alone
reel.begin(&plan);
for &number in &plan.todo {
    reel.make_room(&film, (number, &plan), limits.max_pixels, &Worth::default())?;
    reel.put(&film, number, decode(number, |used| reel.get(used))?);
}
let frame = reel.get(wanted);
```

## Decisions

- **Frames are numbered as they are stored, and each is made only of some with lower numbers.** So one pass from the wanted one
  down to the first finds all that is needed, and for each the last that needs it. A film that says otherwise is refused.
- **There are no saved states.** A frame depends on its own data and the frames it names, and on nothing else: so that going back,
  going on after a stop and jumping are the same thing.
- **`Places` tells when each sample is shown** where a file does not, as AVI: once so many pictures were read that are shown no earlier as the film lets come late,
  and one more, nothing that is still to come can be earlier. *Why not wait for the next key:* a film may have no other.
- **What is let go of** is, of what the frame at hand and those after it do not need, what is worth least to the caller, and then
  what was of no use for longest. *Why:* a film that goes back wants next what it used longest ago. Where all is
  needed and there is no room, that is an error: the caller may clear the reel and try again, or say that it is too much.
- **What a frame is worth is also what others are worth that would be decoded from it.** The caller says how near each is to what comes
  next. *Why:* by that alone, the frames that all those near it are made of went first, and it was worse than going by the last use:
  13 frames decoded for 11, in a film of 20 that went back (2026-12-26). With it, in one of 61 frames of which only the first needs
  no other: 87 for 127 with room for 6, 41 for 48 with room for 20, and the same 21 with room for 40.
- **What the next frame can be made of is worth as much as that one,** though nothing is known of it yet: the caller names those frames, which a codec's
  own rules tell (its places after the last frame that was read). Else one that was shown long ago goes, and is decoded again with all that it needs.
- **`crew` is how threads share the work,** for a codec that says how a frame is read and how a row of it is made (`Craft`). One frame is read
  while others are made, and one is made of another that is not done yet, row by row behind it. What is begun can be left after a row and gone on with
  later, by any thread: so to stop, to jump and to work ahead are the same thing. Rows are begun in their order: what a row waits for is always
  being done by some thread. *Why here:* it was written for HEVC, and H.264 needed the same; the hard part, who waits for whom, is there once
  (Eliminate). It makes no thread itself: the codec hands it those that its caller allows.
- **Reading a frame can be shared too, if its codec says so** (`Went::Apart`): in pieces that do not need each other, as AV1's tiles, each of which a thread takes
  out, reads on in, and puts back. *Why:* frames are read one after the other, as each begins with what one before it left; so where reading is much of the
  work, more threads had nothing to do. In five parts of three films of AV1 the slowest twentieth of the pictures took up to a third less time with it, on four threads.
- **At most 512 frames are held,** as each is looked for among all of them; that search is paid for in the work.
