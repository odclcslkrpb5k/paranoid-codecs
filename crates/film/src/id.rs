//! The numbers of the elements that Matroska and `WebM` are made of (RFC 9559, section 5), with the names that they have there.

/// What the file is: the first element of all.
pub(crate) const EBML: u32 = 0x1A45_DFA3;
/// The film itself, around all that follows.
pub(crate) const SEGMENT: u32 = 0x1853_8067;
/// `SeekHead`: where other elements lie.
pub(crate) const SEEK_HEAD: u32 = 0x114D_9B74;
/// `Seek`: one place in that.
pub(crate) const SEEK: u32 = 0x4DBB;
/// `SeekID`: which element it is of.
pub(crate) const SEEK_ID: u32 = 0x53AB;
/// `SeekPosition`: how far it is from the beginning of the segment.
pub(crate) const SEEK_PLACE: u32 = 0x53AC;
/// `Info`: what is said of the whole film.
pub(crate) const INFO: u32 = 0x1549_A966;
/// `TimestampScale`: how many nanoseconds a unit of time has.
pub(crate) const SCALE: u32 = 0x2A_D7B1;
/// `Duration`: how long the film is, in those units.
pub(crate) const DURATION: u32 = 0x4489;
/// `Tracks`: what is said of all tracks.
pub(crate) const TRACKS: u32 = 0x1654_AE6B;
/// `TrackEntry`: what is said of one.
pub(crate) const TRACK: u32 = 0xAE;
/// `TrackNumber`: the number that blocks have it by.
pub(crate) const TRACK_NUMBER: u32 = 0xD7;
/// `TrackType`: 1 for pictures, 2 for sound, 17 for text.
pub(crate) const TRACK_KIND: u32 = 0x83;
/// `FlagEnabled`: 0 if it is not to be used.
pub(crate) const IS_ENABLED: u32 = 0xB9;
/// `FlagDefault`: 0 if it is not one to be chosen where nobody chooses.
pub(crate) const IS_DEFAULT: u32 = 0x88;
/// `FlagForced`: 1 if it is to be shown also to those who want no subtitles.
pub(crate) const IS_FORCED: u32 = 0x55AA;
/// `DefaultDuration`: how many nanoseconds a sample is long.
pub(crate) const EACH: u32 = 0x23_E383;
/// `CodecID`: the name of the codec.
pub(crate) const CODEC: u32 = 0x86;
/// `CodecPrivate`: what sets the codec up.
pub(crate) const PRIVATE: u32 = 0x63A2;
/// `CodecDelay`: how many nanoseconds of sound come before what is to be heard.
pub(crate) const DELAY: u32 = 0x56AA;
/// `Language`: three letters of ISO 639-2.
pub(crate) const LANGUAGE: u32 = 0x22_B59C;
/// `Video`: what is said of pictures.
pub(crate) const PICTURE: u32 = 0xE0;
/// `PixelWidth`.
pub(crate) const WIDTH: u32 = 0xB0;
/// `PixelHeight`.
pub(crate) const HEIGHT: u32 = 0xBA;
/// `FieldOrder`: which of two fields comes first.
pub(crate) const FIELD_ORDER: u32 = 0x9D;
/// `PixelCropBottom`: how many rows are not to be seen at the lower edge.
pub(crate) const CROP_BOTTOM: u32 = 0x54AA;
/// `PixelCropTop`: the same at the upper one.
pub(crate) const CROP_TOP: u32 = 0x54BB;
/// `PixelCropLeft`: columns at the left one.
pub(crate) const CROP_LEFT: u32 = 0x54CC;
/// `PixelCropRight`: and at the right one.
pub(crate) const CROP_RIGHT: u32 = 0x54DD;
/// `DisplayWidth`: how wide pictures are to be shown.
pub(crate) const SHOWN_WIDTH: u32 = 0x54B0;
/// `DisplayHeight`: and how high.
pub(crate) const SHOWN_HEIGHT: u32 = 0x54BA;
/// `DisplayUnit`: what that is counted in. All units are alike here, but for 4: nobody knows.
pub(crate) const SHOWN_UNIT: u32 = 0x54B2;
/// `Colour`: what is said of colours.
pub(crate) const COLOUR: u32 = 0x55B0;
/// `MatrixCoefficients`, by the numbers of ISO/IEC 23091-2, as are the next two.
pub(crate) const MATRIX: u32 = 0x55B1;
/// `Range`: 1 for some levels only, 2 for all.
pub(crate) const RANGE: u32 = 0x55B9;
/// `TransferCharacteristics`.
pub(crate) const TRANSFER: u32 = 0x55BA;
/// `Primaries`.
pub(crate) const PRIMARIES: u32 = 0x55BB;
/// `MaxCLL`: how light the lightest pixel is.
pub(crate) const MOST: u32 = 0x55BC;
/// `MaxFALL`: and the lightest picture's mean.
pub(crate) const MEAN: u32 = 0x55BD;
/// `MasteringMetadata`: the screen that the film was made on.
pub(crate) const SCREEN: u32 = 0x55D0;
/// `PrimaryRChromaticityX`: the colour of its red lamp; y has the next number, here and of the next three.
pub(crate) const RED: u32 = 0x55D1;
/// `PrimaryGChromaticityX`.
pub(crate) const GREEN: u32 = 0x55D3;
/// `PrimaryBChromaticityX`.
pub(crate) const BLUE: u32 = 0x55D5;
/// `WhitePointChromaticityX`.
pub(crate) const WHITE: u32 = 0x55D7;
/// `LuminanceMax`.
pub(crate) const LIGHTEST: u32 = 0x55D9;
/// `LuminanceMin`.
pub(crate) const DARKEST: u32 = 0x55DA;
/// `Projection`: how pictures lie in space.
pub(crate) const PROJECTION: u32 = 0x7670;
/// `ProjectionPoseRoll`: how far they are turned, in degrees against the clock.
pub(crate) const ROLL: u32 = 0x7675;
/// `Audio`: what is said of sound.
pub(crate) const SOUND: u32 = 0xE1;
/// `SamplingFrequency`.
pub(crate) const RATE: u32 = 0xB5;
/// `Channels`.
pub(crate) const CHANNELS: u32 = 0x9F;
/// `BitDepth`.
pub(crate) const BITS: u32 = 0x6264;
/// `ContentEncodings`: what was done to samples before they were stored.
pub(crate) const ENCODINGS: u32 = 0x6D80;
/// `ContentEncoding`: one such thing.
pub(crate) const ENCODING: u32 = 0x6240;
/// `ContentEncodingScope`: what it was done to. Bit 0 is for samples.
pub(crate) const SCOPE: u32 = 0x5032;
/// `ContentEncodingType`: 0 for compression, 1 for encryption.
pub(crate) const ENCODING_KIND: u32 = 0x5033;
/// `ContentCompression`: how they were compressed.
pub(crate) const COMPRESSION: u32 = 0x5034;
/// `ContentCompAlgo`: 0 for zlib, 3 for what they all begin with being taken off.
pub(crate) const ALGORITHM: u32 = 0x4254;
/// `ContentCompSettings`: what that is.
pub(crate) const STRIPPED: u32 = 0x4255;
/// `Cues`: where decoding can begin.
pub(crate) const CUES: u32 = 0x1C53_BB6B;
/// `CuePoint`: one such time.
pub(crate) const CUE: u32 = 0xBB;
/// `CueTime`: when.
pub(crate) const CUE_TIME: u32 = 0xB3;
/// `CueTrackPositions`: where, for one track.
pub(crate) const CUE_PLACE: u32 = 0xB7;
/// `CueTrack`: which track.
pub(crate) const CUE_TRACK: u32 = 0xF7;
/// `CueClusterPosition`: how far its cluster is from the beginning of the segment.
pub(crate) const CUE_CLUSTER: u32 = 0xF1;
/// `Title`, of the whole film.
pub(crate) const TITLE: u32 = 0x7BA9;
/// `MuxingApp`: what put the film together.
pub(crate) const MUXER: u32 = 0x4D80;
/// `WritingApp`: what that was a part of.
pub(crate) const WRITER: u32 = 0x5741;
/// `DateUTC`: when, in nanoseconds since 2001.
pub(crate) const DATE: u32 = 0x4461;
/// `DocType`: `matroska` or `webm`.
pub(crate) const DOC_TYPE: u32 = 0x4282;
/// `TrackUID`: a number that a track has for life, by which tags have it.
pub(crate) const TRACK_FOR_LIFE: u32 = 0x73C5;
/// `Name`, of a track.
pub(crate) const NAME: u32 = 0x536E;
/// `CodecName`: in words.
pub(crate) const CODEC_NAME: u32 = 0x25_8688;
/// `Tag`: what is said of one thing.
pub(crate) const TAG: u32 = 0x7373;
/// `Targets`: of which.
pub(crate) const TARGETS: u32 = 0x63C0;
/// `TargetTypeValue`: 50 for a film, 30 for a track or chapter, and so on.
pub(crate) const TAG_LEVEL: u32 = 0x68CA;
/// `TagTrackUID`.
pub(crate) const TAG_TRACK: u32 = 0x63C5;
/// `TagEditionUID`.
pub(crate) const TAG_EDITION: u32 = 0x63C9;
/// `TagChapterUID`.
pub(crate) const TAG_CHAPTER: u32 = 0x63C4;
/// `TagAttachmentUID`.
pub(crate) const TAG_FILE: u32 = 0x63C6;
/// `SimpleTag`: one thing that is said, in which more may lie.
pub(crate) const SIMPLE_TAG: u32 = 0x67C8;
/// `TagName`.
pub(crate) const TAG_NAME: u32 = 0x45A3;
/// `TagLanguage`.
pub(crate) const TAG_LANGUAGE: u32 = 0x447A;
/// `TagString`.
pub(crate) const TAG_TEXT: u32 = 0x4487;
/// `TagBinary`.
pub(crate) const TAG_DATA: u32 = 0x4485;
/// `AttachedFile`.
pub(crate) const FILE: u32 = 0x61A7;
/// `FileName`.
pub(crate) const FILE_NAME: u32 = 0x466E;
/// `FileMediaType`.
pub(crate) const FILE_KIND: u32 = 0x4660;
/// `FileData`.
pub(crate) const FILE_DATA: u32 = 0x465C;
/// `Tags`: what is said of the film and its parts.
pub(crate) const TAGS: u32 = 0x1254_C367;
/// `Chapters`: passed over.
pub(crate) const CHAPTERS: u32 = 0x1043_A770;
/// `Attachments`: files within the film.
pub(crate) const ATTACHMENTS: u32 = 0x1941_A469;
/// `Cluster`: some seconds of samples.
pub(crate) const CLUSTER: u32 = 0x1F43_B675;
/// `Timestamp`: a cluster's time, from which its blocks count theirs.
pub(crate) const TIME: u32 = 0xE7;
/// `SimpleBlock`: a block of which nothing more is said.
pub(crate) const SIMPLE_BLOCK: u32 = 0xA3;
/// `BlockGroup`: a block, and what is said of it.
pub(crate) const GROUP: u32 = 0xA0;
/// `Block`: that block.
pub(crate) const BLOCK: u32 = 0xA1;
/// `BlockDuration`: how long it is shown.
pub(crate) const LONG: u32 = 0x9B;
/// `ReferenceBlock`: that it is made of another.
pub(crate) const REFERENCE: u32 = 0xFB;
/// `DiscardPadding`: how many nanoseconds are cut off its end.
pub(crate) const CUT: u32 = 0x75A2;
/// What else a cluster may hold, and is passed over: its place, the length of the one before, silent tracks, encrypted blocks, a sum, and
/// nothing.
pub(crate) const PASSED: [u32; 6] = [0xA7, 0xAB, 0x5854, 0xAF, 0xBF, 0xEC];
