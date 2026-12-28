//! Subtitles as people and programs write them, right and wrong.
#![expect(
    clippy::unwrap_used,
    clippy::string_slice,
    reason = "tests stop where something is wrong"
)]

use paranoid_subtitles::{Decoder, Error, File, Form, Letters, Limits, Place, Style, Text};

fn read(own: &str) -> File {
    File::read(own.as_bytes(), None, Limits::default()).unwrap()
}

/// Each cue as `from-until text`, with `*` for bold, `/` for italic and a colour about what looks so, and `^` or `=` for its place.
fn told(own: &File) -> Vec<String> {
    own.cues.iter().map(|own| format!("{}-{} {}", own.from, own.until, look(&own.text))).collect()
}

fn look(own: &Text) -> String {
    let mut to = String::from(match own.place {
        Place::Top => "^",
        Place::Middle => "=",
        Place::Bottom | _ => "",
    });
    let mut at = 0;
    for mark in &own.marks {
        assert!(at <= mark.from && mark.from < mark.until && mark.style != Style::default());
        to += &own.text[at..mark.from];
        let Style { is_bold, is_italic, colour, .. } = mark.style;
        let colour = colour.map(|own| format!("#{:02x}{:02x}{:02x}:", own[0], own[1], own[2]));
        let sign = if is_bold { "*" } else { "" }.to_owned() + if is_italic { "/" } else { "" };
        to.extend(["[", &sign, &colour.unwrap_or_default(), &own.text[mark.from..mark.until], "]"]);
        at = mark.until;
    }
    to + &own.text[at..]
}

#[test]
fn srt_as_it_is_written() {
    let own = read(
        "\u{FEFF}1\r\n00:00:01,000 --> 00:00:02,500\r\nHello <i>there</i>\r\n<b>you <I>two</I></b>\r\n\r\n\
        2\r\n00:01:02,003 --> 01:00:00,04 X1:10 X2:20\r\n<font face=\"a\" color=\"#ff8000\">orange</font> &amp; <font color=red>red\r\n\r\n\
        3\r\n0:0:1.5 --> 0:0:1.75\r\n{\\an8}{\\i1}up{\\i0} 1 < 2 > <3 a<b\r\n",
    );
    assert_eq!(
        (own.form, own.letters, own.is_guess, own.left_out),
        (Form::Srt, Letters::Utf8, false, 0)
    );
    assert_eq!(
        told(&own),
        [
            "1000-2500 Hello [/there]\n[*you ][*/two]",
            "1500-1750 ^[/up] 1 < 2 > <3 a<b",
            "62003-3600040 [#ff8000:orange] & [#ff0000:red]",
        ]
    );
}

#[test]
fn srt_that_is_careless() {
    // Empty lines within a text, numbers as text, no numbers, no empty line between; times that end before they begin; and nothing to be seen.
    let own = read(
        "00:00:01,000 --> 00:00:02,000\nOne\n\n\ntwo\n7\n\n2\n00:00:03,000 --> 00:00:04,000\n42\n\
        00:00:05,000 --> 00:00:06,000\nthree\n\n4\n00:00:09,000 --> 00:00:08,000\nnever\n\n5\n00:00:10,000 --> 00:00:11,000\n<i></i>\n\n\
        6\n00:00:12,000 --> 00:00:13,000\n<unknown a=1>x</unknown><br>y<br/>z -> <\n",
    );
    assert_eq!(
        told(&own),
        [
            "1000-2000 One\n\n\ntwo\n7",
            "3000-4000 42",
            "5000-6000 three",
            "12000-13000 x\ny\nz -> <"
        ]
    );
    assert_eq!(own.left_out, 1);
}

#[test]
fn web_vtt() {
    let own = read(
        "WEBVTT - title\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000\n\nSTYLE\n::cue { color: red }\n\nNOTE\n00:00 is no time\n\n\
        intro\n00:01.000 --> 00:02.000 line:0 align:start\n<v Fred>Hi &lt;<c.yellow.bg_blue>you</c>&gt;\n\n\
        00:00:02.000 --> 00:00:03.000 position:10% line:50%\n<00:00:02.500>Now\n<ruby>a<rt>b</rt></ruby>&nbsp;&#x41;\n\nnot shown\n\n\
        00:03.000 --> 00:04.000 line:-1\n<lang en>low\n",
    );
    assert_eq!((own.form, own.left_out), (Form::WebVtt, 0));
    assert_eq!(
        told(&own),
        ["1000-2000 ^Hi <[#ffff00:you]>", "2000-3000 =Now\nab\u{A0}A", "3000-4000 low",]
    );
    // One without any is still one.
    assert_eq!(read("WEBVTT\n").cues, []);
}

const ASS: &str = "[Script Info]\nPlayResY: 720\n\n[V4+ Styles]\n\
    Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, \
    ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
    Style: Default,Arial,20,&H00FFFFFF,&H0,&H0,&H0,0,0,0,0,100,100,0,0,1,1,1,2,10,10,10,1\n\
    Style: Sign,Arial,20,&H000000FF,&H0,&H0,&H0,-1,0,0,0,100,100,0,0,1,1,1,8,10,10,10,1\n\n";

#[test]
fn scripts() {
    let own = read(&format!(
        "{ASS}[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:05.00,0:00:06.10,Default,,0,0,0,,Late, with a comma\\Nand {{\\i1\\fad(1,2)}}a{{\\i0}}\\hline\\nend\n\
        Comment: 0,0:00:00.00,0:00:06.00,Default,,0,0,0,,never\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,*Sign,,0,0,0,,Red{{\\r}} still {{\\rDefault}}plain{{\\c&H00FF00&}}green{{\\c}} {{a comment}}{{\\an5}}{{\\an1}}{{\\b0\\1c&HFFFFFF&}}none\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\p1}}m 0 0 l 1 1{{\\p0}}\n\
        Dialogue: 0,0:00:03.00,0:00:04.00,Nobody,,0,0,0,,{{\\t(0,500,\\i1\\c&H0000FF&)\\b1}}bold {{open\n\
        Dialogue: 0,soon,0:00:04.00,Default,,0,0,0,,x\n"
    ));
    assert_eq!((own.form, own.left_out), (Form::Ass, 1));
    assert_eq!(
        told(&own),
        [
            "1000-2000 =[*#ff0000:Red still ]plain[#00ff00:green][#ff0000: ]none",
            "3000-4000 [*bold {open]",
            "5000-6100 Late, with a comma\nand [/a]\u{A0}line end",
        ]
    );
    // The older kind has other numbers for places, and colours in tens.
    let own = read(
        "[Script Info]\n[V4 Styles]\nFormat: Name, PrimaryColour, Bold, Italic, Alignment\nStyle: a,255,0,-1,6\n[Events]\n\
        Format: Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: Marked=0,0:00:01.00,0:00:02.00,a,,0,0,0,,x{\\a2}y\n",
    );
    assert_eq!(told(&own), ["1000-2000 [/#ff0000:xy]"]);
}

#[test]
fn letters_of_all_kinds() {
    let text = "1\n00:00:01,000 --> 00:00:02,000\nÄ€ño\n";
    for (bytes, letters) in [
        (text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>(), Letters::Utf16Low),
        (text.encode_utf16().flat_map(u16::to_be_bytes).collect(), Letters::Utf16High),
    ] {
        let mark: &[u8] = if letters == Letters::Utf16Low { b"\xFF\xFE" } else { b"\xFE\xFF" };
        let own = File::read(&[mark, &bytes].concat(), None, Limits::default()).unwrap();
        assert_eq!(
            (told(&own), own.letters, own.is_guess),
            (vec!["1000-2000 Ä€ño".to_owned()], letters, false)
        );
    }
    let head = b"1\n00:00:01,000 --> 00:00:02,000\n";
    let of = |own: &[u8], named| {
        let own = File::read(&[head, own].concat(), named, Limits::default()).unwrap();
        (own.cues[0].text.text.clone(), own.letters, own.is_guess)
    };
    assert_eq!(of(b"\xC4\x80\xF1o", None), ("Ä€ño".into(), Letters::Windows1252, true));
    assert_eq!(
        of(b"\xCF\xF0\xE8\xE2\xE5\xF2", Some(Letters::Windows1251)),
        ("Привет".into(), Letters::Windows1251, false)
    );
    // One letter that is broken makes no other kind of the whole.

    assert_eq!(
        of(b"\xC3\x84\xC3\xB1\xC3\xB1 \xC3", None),
        ("Äññ \u{FFFD}".into(), Letters::Utf8, true)
    );
}

fn samples(codec: [u8; 4], setup: &[u8], own: &[u8]) -> Vec<String> {
    let mut to = Vec::new();
    Decoder::new(codec, setup).unwrap().sample(own, &mut to).unwrap();
    to.iter().map(look).collect()
}

fn boxed(name: [u8; 4], own: &[u8]) -> Vec<u8> {
    [&u32::try_from(own.len() + 8).unwrap().to_be_bytes(), &name[..], own].concat()
}

#[test]
fn samples_of_tracks() {
    assert_eq!(samples(*b"utf8", b"", b"<i>a</i>\r\nb"), ["[/a]\nb"]);
    assert_eq!(
        samples(*b"ass ", ASS.as_bytes(), b"3,0,Sign,,0,0,0,,no, {\\i1}yes"),
        ["^[*#ff0000:no, ][*/#ff0000:yes]"]
    );
    // 3GPP's: runs of letters, not of bytes.
    let run = |from: u16, until: u16, face: u8, colour: [u8; 4]| {
        [&from.to_be_bytes()[..], &until.to_be_bytes(), &[0, 1, face, 18], &colour].concat()
    };
    let style = [&[0, 2][..], &run(1, 2, 2, [255; 4]), &run(3, 9, 1, [1, 2, 3, 255])].concat();
    let text = "äöü ende";
    let own = [
        &u16::try_from(text.len()).unwrap().to_be_bytes()[..],
        text.as_bytes(),
        &boxed(*b"styl", &style),
    ]
    .concat();
    assert_eq!(samples(*b"tx3g", b"", &own), ["ä[/ö]ü[*#010203: ende]"]);
    let setup = [&[0, 0, 0, 0, 1, 0, 0, 0, 0, 0][..], &[0; 8], &run(0, 0, 2, [255; 4])].concat();
    assert_eq!(samples(*b"tx3g", &setup, b"\0\x01a"), ["^[/a]"]);
    assert_eq!(samples(*b"tx3g", b"", b"\0\0"), Vec::<String>::new());
    // WebVTT in boxes, and bare.
    let one = |line: &[u8], own: &[u8]| {
        boxed(*b"vttc", &[boxed(*b"sttg", line), boxed(*b"payl", own)].concat())
    };
    let own = [one(b"line:0", b"up"), one(b"", b"<b>low</b>")].concat();
    assert_eq!(samples(*b"wvtt", b"", &own), ["^up", "[*low]"]);
    assert_eq!(samples(*b"wvtt", b"", &boxed(*b"vtte", b"")), Vec::<String>::new());
    assert_eq!(samples(*b"wvtt", b"", b"bare <i>text"), ["bare [/text]"]);
    assert_eq!(samples(*b"webv", b"", b"name\nline:0 size:50%\na\nb"), ["^a\nb"]);
    assert_eq!(Decoder::new(*b"c608", b"").unwrap_err(), Error::Unknown);
}

#[test]
fn it_is_within_bounds() {
    let limits = Limits { cues: 2, ..Limits::default() };
    let cue = "1\n00:00:01,000 --> 00:00:02,000\nx\n\n";
    let own = File::read(cue.repeat(5).as_bytes(), None, limits).unwrap();
    assert_eq!((own.cues.len(), own.left_out), (2, 3));
    let limits = Limits { memory: 1000, ..Limits::default() };
    let own = File::read(cue.repeat(500).as_bytes(), None, limits).unwrap();
    assert!((2..20).contains(&own.cues.len()) && own.cues.len() + own.left_out == 500);
    let limits = Limits { bytes: 10, ..Limits::default() };
    assert_eq!(File::read(cue.as_bytes(), None, limits), Err(Error::TooLarge));
    for own in ["", "nothing", "[Script Info]\n", "\0\0\0"] {
        assert_eq!(File::read(own.as_bytes(), None, Limits::default()), Err(Error::Unknown));
    }
    let own = read(&format!("00:00:01,000 --> 00:00:02,000\n{}", "ä".repeat(20_000)));
    assert_eq!((own.cues[0].text.text.len(), own.cues[0].text.is_cut), (1 << 14, true));
    // What looks as if it had to be looked through again and again does not take long.
    let hard = ["<a", "{\\", "&", "<a>", "{\\i1}", "</a>", "1\n00:01->00:02\n<", "{\\r1}", "\r"];
    for own in hard {
        let head = "00:00:01,000 --> 00:00:02,000\n";
        let _any = File::read(
            format!("{head}{}", own.repeat(1_000_000)).as_bytes(),
            None,
            Limits::default(),
        );
        let head = format!("{ASS}[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,a,,0,0,0,,");
        let _any = File::read(
            format!("{head}{}", own.repeat(1_000_000)).as_bytes(),
            None,
            Limits::default(),
        );
    }
}

#[test]
fn what_begins_together_stays_in_order() {
    // (More than two runs of those that are in order, and times that go down.)
    let all: Vec<_> = (0..100u32)
        .map(|own| format!("00:00:{:02},000 --> 00:01:00,000\n{own}!\n\n", (99 - own) / 7))
        .collect();
    let own = read(&all.concat());
    let found: Vec<_> = own.cues.iter().map(|own| (own.from, own.text.text.clone())).collect();
    let mut wanted: Vec<_> =
        (0..100u32).map(|own| (u64::from((99 - own) / 7) * 1000, format!("{own}!"))).collect();
    wanted.sort_by_key(|own| own.0);
    assert_eq!(found, wanted);
}
