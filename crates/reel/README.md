# paranoid-reel

Which frames of a film a picture is made of, and which decoded ones to keep: the part of seeking that is the same for all codecs of
films. No `unsafe` code, no panic sites, no dependencies; it never sees a sample. `paranoid-mpeg2` uses it.

```rust
let plan = reel.plan(&film, wanted, (&mut work, limits.max_work))?;   // film: what each frame is made of, from headers alone
reel.begin(&plan);
for &number in &plan.todo {
    reel.make_room(&film, (number, &plan), limits.max_pixels)?;
    reel.put(&film, number, decode(number, |used| reel.get(used))?);
}
let frame = reel.get(wanted);
```

## Decisions

- **Frames are numbered as they are stored, and each is made only of some with lower numbers.** So one pass from the wanted one
  down to the first finds all that is needed, and for each the last that needs it. A film that says otherwise is refused.
- **There are no saved states.** A frame depends on its own data and the frames it names, and on nothing else: so that going back,
  going on after a stop and jumping are the same thing.
- **What is let go of** is, of what the frame at hand and those after it do not need, what was of no use for longest. Where all is
  needed and there is no room, that is an error: the caller may clear the reel and try again, or say that it is too much.
- **At most 512 frames are held,** as each is looked for among all of them; that search is paid for in the work.
