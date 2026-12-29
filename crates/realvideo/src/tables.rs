//! The small tables. Nothing is published of them. Each number was measured: this decoder was given every value there can be for one that wasn't known,
//! and the one kept with which it makes the same samples as `FFmpeg` out of random data (README.md, docs/provenance.md).

use crate::bits::Bits;
use crate::blocks;
use crate::guess::Way;
use crate::head::Version;
use crate::piece::What;

/// By how much numbers are scaled, in sixteenths, for each scale a piece can have: about a sixth to an eighth more from one to the next.
const SCALES: [i32; 32] = [
    60, 67, 76, 85, 96, 108, 121, 136, 152, 171, 192, 216, 242, 272, 305, 341, 383, 432, 481, 544,
    606, 683, 767, 854, 963, 1074, 1212, 1392, 1566, 1708, 1978, 2211,
];

/// Colours have a finer scale than brightness where that is coarse: the number of the one for the first number of a block, by the piece's own.
const COLOUR_FIRSTS: [u8; 32] = [
    0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 15, 16, 17, 18, 18, 19, 20, 20, 21,
    21, 22, 22, 23, 23,
];

/// The same for all its other numbers.
const COLOUR_OTHERS: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 17, 18, 19, 20, 20, 21, 22, 22,
    23, 23, 24, 24, 25, 25,
];

/// And for the sixteen first numbers of brightness that are told apart: in a macroblock that is guessed as a whole.
const FIRSTS: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 17, 18, 18, 18, 19, 19, 19, 20,
    20, 20, 22, 22, 22, 22,
];

/// In one that is of another picture.
const MOVED_FIRSTS: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 20, 21, 21, 22, 23,
    23, 23, 24, 24, 24, 24,
];

/// And in `RealVideo` 3, where there is only the first kind.
const THIRD_FIRSTS: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 22, 22, 23,
    23, 23, 24, 24, 25, 25,
];

/// By how much `RealVideo` 3 may change a sample beside an edge, by scale.
const LIMITS: [i32; 32] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5,
];

/// `RealVideo` 4: how little the samples on both sides of an edge must differ for it to be smoothed: their difference times this, by 128, is to be 3 or less
/// (2 or 1 for some). Scales below 8 smooth nothing. (Of 8 to 13 some numbers near these would do the same to all differences there are.)
const ALPHAS: [i32; 32] = [
    0, 0, 0, 0, 0, 0, 0, 0, 128, 128, 103, 96, 74, 57, 47, 37, 29, 23, 18, 15, 13, 11, 10, 9, 8, 7,
    6, 5, 4, 3, 2, 1,
];

/// How much less than this samples further from the edge must differ.
const BETAS: [i32; 32] = [
    0, 0, 0, 0, 0, 0, 0, 0, 3, 3, 3, 4, 4, 4, 6, 6, 6, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 13, 14,
    15, 16, 17,
];

/// By how much samples may change that are of another picture.
const WEAK_CLIPS: [i32; 32] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 5, 5,
];

/// And those that are guessed, or whose first numbers are told apart.
const STRONG_CLIPS: [i32; 32] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 5, 5, 5, 7, 8, 9,
];

/// What is added before the division by 128 in the strongest smoothing, for each line, on both sides of the edge: 64 would be to the nearest; it is
/// uneven so that no bands are seen in what is almost flat.
const DITHER: [[i32; 2]; 16] = [
    [64, 64],
    [80, 48],
    [32, 96],
    [96, 32],
    [48, 80],
    [80, 48],
    [64, 48],
    [48, 64],
    [80, 64],
    [64, 64],
    [80, 80],
    [48, 48],
    [96, 32],
    [32, 96],
    [80, 48],
    [64, 64],
];

/// What is added before the division by 64 where a colour lies between samples, by quarters down and across: not 32 everywhere.
const BIAS: [[u16; 4]; 4] = [[0, 16, 32, 16], [32, 28, 32, 28], [0, 32, 16, 32], [32, 28, 32, 0]];

/// Codes are written as their words are in order, from the one of only zeros on: for each what it stands for, and how many bits it has. Here: the ways of
/// the first four blocks of a piece's first macroblocks, a bit for each, 1 for [`Way::Across`] and 0 for [`Way::Mean`].
const TOP: &[u8; 32] = b"35257545f38414e5c5b6669757d7a701";

/// The way of one block, by the way of the one above it (nine rows for each) and of the one on its left.
const ONES: [&[u8; 18]; 81] = [
    b"441477375685642201",
    b"554587773665230211",
    b"130345356656758321",
    b"120255457666853322",
    b"120257378675644322",
    b"231365357646855301",
    b"231387375675446301",
    b"664657378614037221",
    b"822213036656457433",
    b"532387774605346311",
    b"532387774605346311",
    b"746455354606851221",
    b"332377074685645311",
    b"632344047636855411",
    b"342477074685645211",
    b"240487377655446211",
    b"221264044636558472",
    b"332367074655748311",
    b"741457374665842201",
    b"640455458636752211",
    b"460657376614738221",
    b"341467574675840221",
    b"766657378614430221",
    b"120265457636855322",
    b"573787774514630221",
    b"140457376645847221",
    b"741435056656458221",
    b"231377478665543301",
    b"230387774665345311",
    b"831334046646755421",
    b"532377076645148331",
    b"230354148676356441",
    b"241477074665843251",
    b"621223038676355443",
    b"722213035444653584",
    b"322246067666145382",
    b"220244148636557462",
    b"432387773655046311",
    b"736357370615448321",
    b"231334047656856441",
    b"573787771504632241",
    b"221253034434857564",
    b"573787771524034261",
    b"422257378615046372",
    b"822263435606351473",
    b"470787776534231251",
    b"342487770645645211",
    b"221247077685643352",
    b"241477074685643251",
    b"621243237606358453",
    b"470787772564331251",
    b"532387773645046311",
    b"722263135404453584",
    b"522233137606456483",
    b"450587773655236211",
    b"370787772544536211",
    b"221274443606558462",
    b"621253234434750584",
    b"140487377655244261",
    b"521287770645342362",
    b"573787772504431261",
    b"422237078655146372",
    b"221263437606553483",
    b"651557378675430221",
    b"450587375675132261",
    b"140457374665847221",
    b"422233035515756583",
    b"640457378615742241",
    b"221283036454453574",
    b"370787577514436221",
    b"661657378604432271",
    b"370767571544738221",
    b"341477576645840221",
    b"640477473655842211",
    b"741435055646658221",
    b"241477670645543281",
    b"220254146636758442",
    b"221253037646653483",
    b"221244047636558462",
    b"844415055636657221",
    b"150567574675332281",
];

/// Two blocks have one code together where those beside them are alike: the ways above on the right, above, and on the left for which it is so.
const BESIDE: [[u8; 3]; 20] = [
    [0, 0, 0],
    [0, 0, 1],
    [0, 0, 2],
    [1, 1, 0],
    [1, 1, 1],
    [1, 1, 2],
    [1, 1, 5],
    [1, 1, 6],
    [1, 2, 2],
    [2, 1, 1],
    [2, 2, 0],
    [2, 2, 1],
    [2, 2, 2],
    [2, 2, 7],
    [2, 2, 8],
    [2, 7, 2],
    [2, 8, 2],
    [6, 1, 1],
    [7, 2, 2],
    [8, 2, 2],
];

/// And their codes: two ways, and how many bits (`a` to `f` for 10 to 15).
const PAIRS: [&[u8; 243]; 20] = [
    b"065015285115223206046078058168088606024667617239159319269777127107427217728508888\
      82827824844840862955918b13b53b52b64946941951947933a32a74a67a14a03a30a25a36e34e45e\
      37e78c85d84d75f73f57e86d65c58c71c68c70b56b54d17d76d63d87b81a80a38c35c48c43c83a001",
    b"77862846a33a68a52a18a05a31a25a42804851844840932955941926924930927957d36d84d76d81b\
      83c78c73e45e85f75f86e87c56b53b80b67b35c34c43c37c82a70c65c74c71c54c48c63c58c729649\
      07b03b47b38b889206016606286165025617507139089239179667147067217157104004224124111",
    b"10701724712788583870814a08a46a25a87844842860850861951971966915904941933917c03c34c\
      18c86a68d67d63e57e75e65e45d36d58d54d43c37c56c53c74a62a85a78a07b05b35b13b84964b55b\
      76b73b47b38b52b48b115005215205824284816806318308408328168068268238276026776726221",
    b"88982950b47b74d43d76d75d68b24b00b37b30b54944964958936a34a65a40a06a03a20a17a08c04c\
      48c45c87a84c71c85d78d80f73f07e86d63c57c70c67c77a72a83a81a327287189059429389527148\
      028258238666568538628608358338468418215125107017267137615224164276156556316514111",
    b"13710727714766544941953946925918935933968b63b88b71b34b24b50b47b37c08c48c45c82a74d\
      70d84d76d30d04d57d43d83c78c86e85e73f07f80f75f87c65956903b00b20b06b729527317627607\
      21515551522516412402801823817855677864858a54a81a67a36a05a40a38a288268428328614111",
    b"22211223713732725772545c40c57c50c03c00c30c08c86b75b80c68c43d04d47e07e48d65a58a85a\
      84a78964967b63b74b73b06b05b44b37b87883846a42a54a53a18a17a36a34a667557389249569419\
      029019209149165125615275266156316286214886826628608768708338108528358716516816776",
    b"165125615225513216156526316554817667469429629549149019259239277137567417358338588\
      53826810832828884b77b43d00d68d47d85b45b34b57b50b05c03c37c30c87a86c76c08f07f80f75f\
      70d73e04e78e74e63c48c71c67c82965917b06b24b20b88983860844a40a72a64a18a02a38a36a111",
    b"66501514903924923962708b04b35b20b72963b58b70b68b48b45b54b53b269259659449137057517\
      41761316412410806828827860640a32a56a52a17a00a31a18a73e30e75e74e88c84d83d86e80e85d\
      43c38c87c47c76b71b50d37d78d57d82b77a67a33c07c36c34c81a468428648558156026226216111",
    b"222212127017167157825887877429409609449069059319109667617837767265255725275814114\
      46841884862813802824820880b75b65c63c68d54d37e07e57f30f50e52b48b73b67b74a55a53c47c\
      58c56c34c04c43c38c70964917b00b45b36b78986885833a32a51a35a08a03a18a14a286236776716",
    b"21714732727710572967982977944940954945941a37a68a56a08a01a24a13a78b48b04d03d43d05d\
      81b25b07b47b35b34c06c46c36c88a84d83d75e74e76f73f86f85f70d65d80d71d57c53c87c63c517\
      507239189339319617123624224028008178158666558428648588268208388308286166606526111",
    b"22200211501520708788762727502307606621612628487866832a30a38a33a15a14a25a17a268248\
      60842878971984981944923952950980a70a35c13c48c46c83a51a40a64a61a55b47b74b58b18b03b\
      41b31b73c68c43e36e57e45e85c56c54c67c65c76b75b37d34d63d53d86b776726058048168108826",
    b"22312327621614801820815862602600616610660717772766728507a06a18a13a82855a40a78a71a\
      25a23a32a31a42826861852824908950944977737d34d63d57d87b84c80c86d83d45e36e85e73e70b\
      68b81b74b33c03c38c35c88a56c54c76c75c46c43c53c48c64951958b47b67b65b05b04b41b30b111",
    b"44940966960923916932930907b06b18b14b86950b47b75b55b33b31b41b35b809709849839787717\
      87781777612638a25a52a51a08a01a17a15a58c54c68c67c34c13c48c46c04d03d36d05d85b56e45e\
      65e57e73c43d37d63d53d64a61a76a74a248108628428215115027007267207885284274824724221",
    b"284274716706876786824222773723079019149089817669629809759409259519509027007267207\
      42824852844816810823817864a60a86a83a46a41a55a54a48b47b58b56b18b04b35b31b57c38c34e\
      03e63e53e67c13c05c36c33c73b61b43d37d68e65e45d85b76874815a06a32a30a848125115885215",
    b"77612681678672438933950944923901931925934b13b37b35b86958c55c73c68c43c04c54c53c64b\
      46b65d63d57e45e67d05d03d56d36d62952983966942732780771710808824816887618a17a47a41a\
      07a06a15a14a75a74a85a76a51a48a61a60a408308848708222823283215115027007267207275883",
    b"82527508907916910962776974950b41b86b67b15b14b38b17b409239619429117027267207723774\
      28412801860824888652a44a75a64a25a06a32a30a55c51c68c58c46c33c48c47c43d37d56d54d13d\
      03d35d34d85c73c65d63d45e36e57e53e83a80a05c04c31c18c84a708668878818216006786716221",
    b"725275877817429339529509169089319239027007787207823884284388328718628248108308268\
      64b61b76b75b44b18b58b55b54c48c45e43e57e46e73c35c34c37c36c04d03d13d05d85b65d63d68d\
      67d47d41d56d53d70960907b06b15b14b84983880866a51a86a74a17a01a40a25a126116776216221",
    b"61415427825832828806801824817878d75d87e80e85d08d07d73d70d48c47c84c83c81b71b88b86b\
      76a74a30c04c43c37c82a72967920b03b57b45b77952836841a38a68a58a05a00a34a33a556266606\
      566112663163645515109029239189627549539659639409359509429317137467447145125225215",
    b"84781732925986983910904923914962726770766742824864844887675a71a85a80a55a52a67a61a\
      50b48b58b51b18b15b38b30b33c31c65c41c05c03c13c08c37d36d53d43d60b73c68c63d57d45e35e\
      56e54e78876840a34a47a46a06a01a17a07a775285027007127117885724274206166746216824221",
    b"275215885725283126116836776824807787259249389329089019189169207027267237818748868\
      84810800862861804b03b13b06b76958b51b64b60b31b17b41b35b44942970966933a15a48a40a878\
      65c55c67d63d54e07e57e56e46c45c50c47c73b68b30d14d53d43d75b71a52a34c05c37c36c85a221",
];

/// What the next macroblock is, by what is most common beside it: a number of [`WHATS`], or 12 (`c`) for one with a scale of its own. That is in no film
/// at hand, and nobody says how it would go on.
const MOVED_KINDS: [(What, &[u8; 16]); 7] = [
    (What::Alone, b"c7b7368594231201"),
    (What::Whole, b"c7378695b4032211"),
    (What::One, b"93833414c505b421"),
    (What::Four, b"3222c6b615048392"),
    (What::Rows, b"c7b7160534938221"),
    (What::Columns, b"c7b7160534839221"),
    (What::Mixed, b"c7370685941322b1"),
];

/// The same in a picture between two others.
const BETWEEN_KINDS: [(What, &[u8; 14]); 6] = [
    (What::Alone, b"4202c5a5741352"),
    (What::Whole, b"c6a67504435211"),
    (What::Before, b"c606a514735241"),
    (What::After, b"4313c505a47351"),
    (What::Between, b"c60615a4437251"),
    (What::Both, b"c60615a4435271"),
];

/// `RealVideo` 3 has a number for each two blocks: which rank each of them has among the ways it may be.
const RANKS: &[u8; 162] =
    b"000110110220033012210440311305502214410632152351600742243361167008524325341744718\
      062355326182772815445366382465564287337655674478338758457486676588567867768877888";

/// The ways by rank, nine for each way on the left (in the first nine there is none), a row for each way above (none in the first). 9 is no way.
const THIRD_WAYS: [&[u8; 90]; 10] = [
    b"099999999029999999999999999209999999999999999999999999999999999999999999999999999999999999",
    b"019999999021648573102654387280174365201385476201467835015263847016247583270148635280173456",
    b"109999999125630487162530487217683504125368470162045873152638407160245738217608543127834560",
    b"999999999021876543120657483287106435208137546204178635201584673206147853278105463287104365",
    b"999999999021358647102536487281035764325814670420615837531286407160245837270154863283510764",
    b"999999999206147583162045378287640153421068357426015783125063478640127538274601853287461350",
    b"999999999512368047156320487215368740531268470162458037513620847165204378271650834251368407",
    b"999999999162054378165423078216748530216584307641205783165230487614027538274615083216847350",
    b"999999999204761853612047583278016435240831765427061853210856743264170583274086153287410365",
    b"999999999208134657120685734287103654832510476204851763210853647216084573278406153283074165",
];

/// Codes of up to seven bits, by the next seven: what they stand for, and in the last three bits how many they have.
type Short = [u8; 128];

/// What a letter of the tables above stands for.
#[expect(clippy::arithmetic_side_effects, reason = "when compiled")]
const fn value(letter: u8) -> u8 {
    if letter < b'a' { letter - b'0' } else { letter - b'a' + 10 }
}

#[expect(clippy::indexing_slicing, clippy::arithmetic_side_effects, reason = "when compiled")]
const fn short(own: &[u8]) -> Short {
    let mut to = [0; 128];
    let (mut at, mut from) = (0, 0);
    while from < own.len() {
        let long = value(own[from + 1]);
        let mut count = 0;
        while count < 128 >> long {
            to[at] = value(own[from]) << 3 | long;
            (at, count) = (at + 1, count + 1);
        }
        from += 2;
    }
    assert!(at == 128, "codes that are not all there are");
    to
}

fn read_short(own: &Short, bits: &mut Bits<'_>) -> u8 {
    let next = usize::try_from(bits.next().wrapping_shr(25)).unwrap_or(0);
    let own = own.get(next).copied().unwrap_or(0);
    bits.skip((own & 7).into());
    own.wrapping_shr(3)
}

/// Those of [`TOP`], to be looked up by the next 7 bits: made when this is compiled, as are all of these.
static TOP_CODES: Short = short(TOP);

/// The codes of one way, for each pair of ways beside it, to be looked up in the same way.
#[expect(clippy::indexing_slicing, reason = "when compiled")]
static ONE_CODES: [Short; 81] = {
    let mut to = [[0; 128]; 81];
    let mut at = 0;
    while at < 81 {
        to[at] = short(ONES[at]);
        at += 1;
    }
    to
};

/// How many bits of a code of two ways are looked up at once: few codes have more.
const QUICK: u32 = 9;

/// Codes of two ways.
struct Two {
    /// By the next bits: what they stand for, and in the last four bits how many they have; 0 where they have more.
    quick: [u16; 1 << QUICK],
    /// All of them in order: nine times the first way and the second, and how many bits.
    all: [(u8, u8); 81],
}

/// The codes of two ways at once, for each of the 20 surroundings that have such.
#[expect(clippy::indexing_slicing, clippy::as_conversions, reason = "when compiled")]
static TWO_CODES: [Two; PAIRS.len()] = {
    let mut to = [const { Two { quick: [0; 1 << QUICK], all: [(0, 0); 81] } }; PAIRS.len()];
    let mut table = 0;
    while table < PAIRS.len() {
        let (mut code, mut at) = (0u32, 0);
        while at < 81 {
            let from = PAIRS[table];
            let what = value(from[at * 3]) * 9 + value(from[at * 3 + 1]);
            let long = value(from[at * 3 + 2]);
            to[table].all[at] = (what, long);
            let next = code + (0x1_0000 >> long);
            while (long as u32) <= QUICK && code < next {
                to[table].quick[(code >> (16 - QUICK)) as usize] = (what as u16) << 4 | long as u16;
                code += 1 << (16 - QUICK);
            }
            (code, at) = (next, at + 1);
        }
        assert!(code == 0x1_0000, "codes that are not all there are");
        table += 1;
    }
    to
};

/// Which of those it is by what is beside (81 times the way above on the right, 9 times that above, and that on the left); or none.
#[expect(
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "when compiled"
)]
static TWO_BESIDE: [u8; 729] = {
    let mut to = [u8::MAX; 729];
    let mut at = 0;
    while at < BESIDE.len() {
        let [right, above, left] = BESIDE[at];
        to[right as usize * 81 + above as usize * 9 + left as usize] = at as u8;
        at += 1;
    }
    to
};

impl Two {
    fn read(&self, bits: &mut Bits<'_>) -> [Way; 2] {
        let next = bits.next().wrapping_shr(16);
        let place = usize::try_from(next.wrapping_shr(16 - QUICK)).unwrap_or(0);
        let own = self.quick.get(place).copied().unwrap_or(0);
        let [own, long] = if own > 0 { [own.wrapping_shr(4), own & 15] } else { self.longer(next) };
        bits.skip(long.into());
        [way((own / 9).into()), way((own % 9).into())]
    }

    #[cold]
    fn longer(&self, next: u32) -> [u16; 2] {
        let mut end = 0u32;
        for (own, long) in &self.all {
            end = end.wrapping_add(0x1_0000u32.wrapping_shr((*long).into()));
            if next < end {
                return [(*own).into(), (*long).into()];
            }
        }
        [0; 2]
    }
}

fn way(own: usize) -> Way {
    Way::ALL.get(own).copied().unwrap_or_default()
}

/// The first row of blocks of macroblocks that have none of their piece above.
pub(crate) fn ways_top(bits: &mut Bits<'_>) -> [Way; 4] {
    let own = read_short(&TOP_CODES, bits);
    [8, 4, 2, 1].map(|bit| if own & bit > 0 { Way::Across } else { Way::Mean })
}

/// A row of four blocks by those above and the one on its left: none of them where the piece has none.
pub(crate) fn ways(bits: &mut Bits<'_>, above: [Option<Way>; 4], left: Option<Way>) -> [Way; 4] {
    let [a, b, c, d] = above;
    let beside = [(a, b), (b, c), (c, d), (d, None)];
    let mut to = [Way::Mean; 4];
    let mut left = left;
    let mut second = None;
    for (to, (above, right)) in to.iter_mut().zip(beside) {
        *to = match (second.take(), above, left) {
            (Some(own), _, _) => own,
            (None, Some(above), Some(left)) => {
                let place = above.number().wrapping_mul(9).wrapping_add(left.number());
                let two = right.and_then(|right| {
                    let place = right.number().wrapping_mul(81).wrapping_add(place);
                    TWO_CODES.get(usize::from(*TWO_BESIDE.get(place)?))
                });
                if let Some(two) = two {
                    let [own, next] = two.read(bits);
                    second = Some(next);
                    own
                } else {
                    ONE_CODES.get(place).map_or(Way::Mean, |own| way(read_short(own, bits).into()))
                }
            }
            // At the edges there is little to choose.
            (None, None | Some(Way::Mean | Way::Down), None) => {
                if bits.flag() {
                    Way::Mean
                } else {
                    Way::Down
                }
            }
            (None, None, Some(Way::Mean | Way::Across)) => {
                if bits.flag() {
                    Way::Mean
                } else {
                    Way::Across
                }
            }
            (None, _, _) => Way::Mean,
        };
        left = Some(*to);
    }
    to
}

/// The same of `RealVideo` 3. `None` if there is no such way there.
pub(crate) fn ways_third(
    bits: &mut Bits<'_>,
    above: [Option<Way>; 4],
    left: Option<Way>,
) -> Option<[Way; 4]> {
    let mut to = [Way::Mean; 4];
    let mut left = left;
    let place = |own: Option<Way>| own.map_or(0, |own| own.number().wrapping_add(1));
    let (to_twos, _) = to.as_chunks_mut::<2>();
    let (above_twos, _) = above.as_chunks::<2>();
    let (ranks, _) = RANKS.as_chunks::<2>();
    for (to, above) in to_twos.iter_mut().zip(above_twos) {
        let ranks = ranks.get(usize::try_from(bits.woven()?).ok()?)?;
        for ((to, above), rank) in to.iter_mut().zip(above).zip(ranks) {
            let rank = usize::from(rank.wrapping_sub(b'0'));
            let row = THIRD_WAYS.get(place(*above))?;
            let own = row.get(place(left).wrapping_mul(9).wrapping_add(rank))?;
            *to = *Way::ALL.get(usize::from(own.wrapping_sub(b'0')))?;
            left = Some(*to);
        }
    }
    Some(to)
}

/// All that a letter of the tables of kinds can stand for.
const WHATS: [What; 12] = [
    What::Alone,
    What::Whole,
    What::One,
    What::Four,
    What::Before,
    What::After,
    What::Still,
    What::Between,
    What::Rows,
    What::Columns,
    What::Both,
    What::Mixed,
];

/// What a macroblock of `RealVideo` 4 is. `None` if it has a scale of its own.
pub(crate) fn kind(bits: &mut Bits<'_>, common: What, is_between: bool) -> Option<What> {
    let own = if is_between {
        BETWEEN_CODES.iter().find(|own| own.0 == common)
    } else {
        MOVED_CODES.iter().find(|own| own.0 == common)
    };
    WHATS.get(usize::from(read_short(&own?.1, bits))).copied()
}

/// The kinds of macroblocks in pictures made of an earlier one, by what is most common beside, to be looked up.
#[expect(clippy::indexing_slicing, reason = "when compiled")]
static MOVED_CODES: [(What, Short); MOVED_KINDS.len()] = {
    let mut to = [(What::Alone, [0; 128]); MOVED_KINDS.len()];
    let mut at = 0;
    while at < to.len() {
        to[at] = (MOVED_KINDS[at].0, short(MOVED_KINDS[at].1));
        at += 1;
    }
    to
};

/// The same for pictures between two others.
#[expect(clippy::indexing_slicing, reason = "when compiled")]
static BETWEEN_CODES: [(What, Short); BETWEEN_KINDS.len()] = {
    let mut to = [(What::Alone, [0; 128]); BETWEEN_KINDS.len()];
    let mut at = 0;
    while at < to.len() {
        to[at] = (BETWEEN_KINDS[at].0, short(BETWEEN_KINDS[at].1));
        at += 1;
    }
    to
};

/// How `RealVideo` 4 smooths at some scale: see the tables above.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edge {
    pub(crate) alpha: i32,
    pub(crate) beta: i32,
    /// Of samples of another picture, and of those that are guessed.
    pub(crate) clips: [i32; 2],
}

fn at<T: Copy + Default>(own: &[T; 32], scale: u8) -> T {
    own.get(usize::from(scale)).copied().unwrap_or_default()
}

pub(crate) fn edge(scale: u8) -> Edge {
    let clips = [at(&WEAK_CLIPS, scale), at(&STRONG_CLIPS, scale)];
    Edge { alpha: at(&ALPHAS, scale), beta: at(&BETAS, scale), clips }
}

pub(crate) fn limit(scale: u8) -> i32 {
    at(&LIMITS, scale)
}

/// Of one of sixteen lines: on the left of or above the edge, and on the other side.
pub(crate) fn dither(line: usize) -> [i32; 2] {
    DITHER.get(line).copied().unwrap_or([64; 2])
}

/// For so many quarters across and down.
pub(crate) fn bias(across: usize, down: usize) -> u16 {
    BIAS.get(down).and_then(|row| row.get(across)).copied().unwrap_or(32)
}

/// By how much to scale what a macroblock has: of brightness, of colour, and first numbers that are told apart.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Scales {
    pub(crate) own: blocks::Scales,
    pub(crate) colour: blocks::Scales,
    pub(crate) firsts: blocks::Scales,
}

pub(crate) fn scales(version: Version, scale: u8, is_moved: bool) -> Scales {
    let own = at(&SCALES, scale);
    let by = |table: &[u8; 32]| at(&SCALES, at(table, scale));
    let first = by(match (version, is_moved) {
        (Version::Third, _) => &THIRD_FIRSTS,
        (Version::Fourth, false) => &FIRSTS,
        (Version::Fourth, true) => &MOVED_FIRSTS,
    });
    let others = by(&COLOUR_OTHERS);
    Scales {
        own: [own; 3],
        colour: [by(&COLOUR_FIRSTS), others, others],
        firsts: [first, first, own],
    }
}
