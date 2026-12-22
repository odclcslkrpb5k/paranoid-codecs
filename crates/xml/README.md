# paranoid-xml

An XML reader for untrusted documents, held to the Paranoid standard: no dependencies, no `unsafe`,
no panic sites of its own; every limit is enforced and all work is metered. It is meant for any XML
a paranoid project reads: SVG first, then Mainsheet's XPS and EPUB.

```rust
let read = paranoid_xml::text(bytes)?;               // UTF-8, UTF-16 or ISO-8859-1
let mut reader = Reader::new(&read.text, Options::default());
while let Some(event) = reader.next_event()? {
    match event.kind {
        Kind::Start(start) if start.name().is(SVG, "path") => draw(start.attribute(None, "d")),
        Kind::Start(_) => reader.skip_element()?,
        _ => {}
    }
}
```

It reads XML 1.0 (fifth edition) with Namespaces 1.0, and stops at the first error, saying at which
byte. What came before the error stands, and `Reader::work` counts it whatever the outcome.

## Decisions

- **Events, not a tree.** *Why:* a tree's memory is the document's to choose, and Mainsheet's pages are
  read once. A caller that wants a tree builds the one it needs. An event lasts until the next call;
  values and text are `Cow`s that borrow from the document itself, and so outlive it, unless something
  in them had to change.
- **Text comes in any number of pieces.** `CDATA`, a comment within it or a long run of references
  each end one. *Why:* no piece then needs a limit, and none is copied to be joined.
- **No entity a document declares is expanded unless the caller asks.** *Why:* entities within entities
  are the classic attack (a kilobyte that becomes gigabytes), and one outside the document is a way to
  read other files. Asked for (some drawing programs write them), they are capped in what they expand to,
  each use counting 16 bytes more so that empty ones are not free, and in how deep they stand; one that
  holds markup is refused, and those outside the document are never read. The caller may give a table of
  names it knows (`&nbsp;`).
- **An undeclared prefix is reported, not refused** (`Namespace::Undeclared`). It is an error in Namespaces
  in XML, but real drawings forget `xmlns:xlink`, and the caller knows what it can do without.
- **Otherwise strict.** *Why:* two readers that repair a document differently see two documents, which is
  how filters are passed. No tag soup.
- **Declarations of elements, attributes and notations are passed over,** neither checked nor used: an
  attribute gets no default from one. *Why:* they matter to validation, which nothing here does.
- **Comments and instructions are given as written,** without normalising their line ends. *Why:* they are
  then always borrowed, and nobody draws them.
- **Attributes are compared each with every other** for the duplicates XML forbids, by namespace and
  local name too, under a limit of 512 an element, and charged. *Why:* it needs no memory, no hash an
  attacker could aim at, and no sort.
- **No limit on names or values.** They are borrowed, or no longer than the document and what
  `Limits::max_expansion` allows.
- **expat's answers.** `tests/conformance.rs` has expat 2.7.4 (`tools/reference/xml.c`) read about 130 written
  documents and 100,000 made by damaging them: both accept the same ones and give the same events. They
  differ on purpose in the four ways above (undeclared prefixes, entities that hold markup, unchecked
  declarations, comments' line ends) and in the letters names may have, where expat keeps to the
  fourth edition.
