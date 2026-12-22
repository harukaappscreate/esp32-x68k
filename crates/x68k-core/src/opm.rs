//! YM2151 (OPM) 8-channel, 4-operator FM synthesizer (pure integer, `no_std`).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! X68000: 4 MHz clock (native sample rate = 4 MHz / 64 = 62,500 Hz),
//! IRQ to MFP GPIP3 (active low), CT1 selects the ADPCM clock
//! (0 = 8 MHz, 1 = 4 MHz), CT2 drives the FDC ready line.

use alloc::vec::Vec;

const NATIVE_RATE: u64 = 62_500;
const ENV_MAX: u32 = 0x3FF;
const ENV_OFF_THRESH: u32 = 0x3F0;

#[cfg_attr(target_arch = "xtensa", link_section = ".data")]
static LOG_SIN_TABLE: [u16; 256] = [
    2137, 1731, 1543, 1419, 1326, 1252, 1190, 1137, 1091, 1050, 1013, 979, 949, 920, 894, 869,
    846, 825, 804, 785, 767, 749, 732, 717, 701, 687, 672, 659, 646, 633, 621, 609,
    598, 587, 576, 566, 556, 546, 536, 527, 518, 509, 501, 492, 484, 476, 468, 461,
    453, 446, 439, 432, 425, 418, 411, 405, 399, 392, 386, 380, 375, 369, 363, 358,
    352, 347, 341, 336, 331, 326, 321, 316, 311, 307, 302, 297, 293, 289, 284, 280,
    276, 271, 267, 263, 259, 255, 251, 248, 244, 240, 236, 233, 229, 226, 222, 219,
    215, 212, 209, 205, 202, 199, 196, 193, 190, 187, 184, 181, 178, 175, 172, 169,
    167, 164, 161, 159, 156, 153, 151, 148, 146, 143, 141, 138, 136, 134, 131, 129,
    127, 125, 122, 120, 118, 116, 114, 112, 110, 108, 106, 104, 102, 100, 98, 96,
    94, 92, 91, 89, 87, 85, 83, 82, 80, 78, 77, 75, 74, 72, 70, 69,
    67, 66, 64, 63, 62, 60, 59, 57, 56, 55, 53, 52, 51, 49, 48, 47,
    46, 45, 43, 42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 32, 31, 30,
    29, 28, 27, 26, 25, 24, 23, 23, 22, 21, 20, 20, 19, 18, 17, 17,
    16, 15, 15, 14, 13, 13, 12, 12, 11, 10, 10, 9, 9, 8, 8, 7,
    7, 7, 6, 6, 5, 5, 5, 4, 4, 4, 3, 3, 3, 2, 2, 2,
    2, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0,
];

#[cfg_attr(target_arch = "xtensa", link_section = ".data")]
static EXP4_TABLE: [u16; 256] = times_4([
    2042, 2037, 2031, 2026, 2020, 2015, 2010, 2004, 1999, 1993, 1988, 1983, 1977, 1972, 1966, 1961,
    1956, 1951, 1945, 1940, 1935, 1930, 1924, 1919, 1914, 1909, 1904, 1898, 1893, 1888, 1883, 1878,
    1873, 1868, 1863, 1858, 1853, 1848, 1843, 1838, 1833, 1828, 1823, 1818, 1813, 1808, 1803, 1798,
    1794, 1789, 1784, 1779, 1774, 1769, 1765, 1760, 1755, 1750, 1746, 1741, 1736, 1732, 1727, 1722,
    1717, 1713, 1708, 1704, 1699, 1694, 1690, 1685, 1681, 1676, 1672, 1667, 1663, 1658, 1654, 1649,
    1645, 1640, 1636, 1631, 1627, 1623, 1618, 1614, 1609, 1605, 1601, 1596, 1592, 1588, 1584, 1579,
    1575, 1571, 1566, 1562, 1558, 1554, 1550, 1545, 1541, 1537, 1533, 1529, 1525, 1520, 1516, 1512,
    1508, 1504, 1500, 1496, 1492, 1488, 1484, 1480, 1476, 1472, 1468, 1464, 1460, 1456, 1452, 1448,
    1444, 1440, 1436, 1433, 1429, 1425, 1421, 1417, 1413, 1409, 1406, 1402, 1398, 1394, 1391, 1387,
    1383, 1379, 1376, 1372, 1368, 1364, 1361, 1357, 1353, 1350, 1346, 1342, 1339, 1335, 1332, 1328,
    1324, 1321, 1317, 1314, 1310, 1307, 1303, 1300, 1296, 1292, 1289, 1286, 1282, 1279, 1275, 1272,
    1268, 1265, 1261, 1258, 1255, 1251, 1248, 1244, 1241, 1238, 1234, 1231, 1228, 1224, 1221, 1218,
    1214, 1211, 1208, 1205, 1201, 1198, 1195, 1192, 1188, 1185, 1182, 1179, 1176, 1172, 1169, 1166,
    1163, 1160, 1157, 1154, 1150, 1147, 1144, 1141, 1138, 1135, 1132, 1129, 1126, 1123, 1120, 1117,
    1114, 1111, 1108, 1105, 1102, 1099, 1096, 1093, 1090, 1087, 1084, 1081, 1078, 1075, 1072, 1069,
    1066, 1064, 1061, 1058, 1055, 1052, 1049, 1046, 1044, 1041, 1038, 1035, 1032, 1030, 1027, 1024,
]);

const fn times_4(mut t: [u16; 256]) -> [u16; 256] {
    let mut i = 0;
    while i < 256 {
        t[i] <<= 2;
        i += 1;
    }
    t
}

const KC_KF_STEP_OCT7: [u32; 768] = [
    41573, 41610, 41648, 41685, 41723, 41761, 41798, 41836, 41874, 41912, 41950, 41987,
    42025, 42063, 42101, 42139, 42177, 42215, 42254, 42292, 42330, 42368, 42406, 42445,
    42483, 42521, 42560, 42598, 42637, 42675, 42714, 42752, 42791, 42829, 42868, 42907,
    42946, 42984, 43023, 43062, 43101, 43140, 43179, 43218, 43257, 43296, 43335, 43374,
    43413, 43452, 43492, 43531, 43570, 43610, 43649, 43688, 43728, 43767, 43807, 43846,
    43886, 43926, 43965, 44005, 44045, 44084, 44124, 44164, 44204, 44244, 44284, 44324,
    44364, 44404, 44444, 44484, 44524, 44565, 44605, 44645, 44685, 44726, 44766, 44807,
    44847, 44887, 44928, 44969, 45009, 45050, 45090, 45131, 45172, 45213, 45254, 45294,
    45335, 45376, 45417, 45458, 45499, 45540, 45581, 45623, 45664, 45705, 45746, 45788,
    45829, 45870, 45912, 45953, 45995, 46036, 46078, 46119, 46161, 46203, 46244, 46286,
    46328, 46370, 46412, 46454, 46496, 46538, 46580, 46622, 46664, 46706, 46748, 46790,
    46833, 46875, 46917, 46959, 47002, 47044, 47087, 47129, 47172, 47214, 47257, 47300,
    47342, 47385, 47428, 47471, 47514, 47557, 47600, 47643, 47686, 47729, 47772, 47815,
    47858, 47901, 47944, 47988, 48031, 48074, 48118, 48161, 48205, 48248, 48292, 48336,
    48379, 48423, 48467, 48510, 48554, 48598, 48642, 48686, 48730, 48774, 48818, 48862,
    48906, 48950, 48994, 49039, 49083, 49127, 49172, 49216, 49260, 49305, 49349, 49394,
    49439, 49483, 49528, 49573, 49617, 49662, 49707, 49752, 49797, 49842, 49887, 49932,
    49977, 50022, 50067, 50112, 50158, 50203, 50248, 50294, 50339, 50384, 50430, 50476,
    50521, 50567, 50612, 50658, 50704, 50750, 50795, 50841, 50887, 50933, 50979, 51025,
    51071, 51117, 51163, 51210, 51256, 51302, 51349, 51395, 51441, 51488, 51534, 51581,
    51627, 51674, 51721, 51767, 51814, 51861, 51908, 51955, 52001, 52048, 52095, 52142,
    52190, 52237, 52284, 52331, 52378, 52426, 52473, 52520, 52568, 52615, 52663, 52710,
    52758, 52805, 52853, 52901, 52949, 52996, 53044, 53092, 53140, 53188, 53236, 53284,
    53332, 53380, 53429, 53477, 53525, 53574, 53622, 53670, 53719, 53767, 53816, 53864,
    53913, 53962, 54010, 54059, 54108, 54157, 54206, 54255, 54304, 54353, 54402, 54451,
    54500, 54549, 54599, 54648, 54697, 54747, 54796, 54846, 54895, 54945, 54994, 55044,
    55094, 55143, 55193, 55243, 55293, 55343, 55393, 55443, 55493, 55543, 55593, 55643,
    55694, 55744, 55794, 55845, 55895, 55945, 55996, 56047, 56097, 56148, 56198, 56249,
    56300, 56351, 56402, 56453, 56504, 56555, 56606, 56657, 56708, 56759, 56810, 56862,
    56913, 56964, 57016, 57067, 57119, 57171, 57222, 57274, 57326, 57377, 57429, 57481,
    57533, 57585, 57637, 57689, 57741, 57793, 57845, 57897, 57950, 58002, 58054, 58107,
    58159, 58212, 58264, 58317, 58370, 58422, 58475, 58528, 58581, 58634, 58687, 58740,
    58793, 58846, 58899, 58952, 59005, 59059, 59112, 59165, 59219, 59272, 59326, 59379,
    59433, 59487, 59540, 59594, 59648, 59702, 59756, 59810, 59864, 59918, 59972, 60026,
    60080, 60134, 60189, 60243, 60297, 60352, 60406, 60461, 60515, 60570, 60625, 60679,
    60734, 60789, 60844, 60899, 60954, 61009, 61064, 61119, 61174, 61230, 61285, 61340,
    61396, 61451, 61507, 61562, 61618, 61673, 61729, 61785, 61841, 61896, 61952, 62008,
    62064, 62120, 62176, 62232, 62289, 62345, 62401, 62458, 62514, 62570, 62627, 62683,
    62740, 62797, 62853, 62910, 62967, 63024, 63081, 63138, 63195, 63252, 63309, 63366,
    63423, 63480, 63538, 63595, 63653, 63710, 63768, 63825, 63883, 63940, 63998, 64056,
    64114, 64172, 64230, 64288, 64346, 64404, 64462, 64520, 64578, 64637, 64695, 64754,
    64812, 64871, 64929, 64988, 65046, 65105, 65164, 65223, 65282, 65341, 65400, 65459,
    65518, 65577, 65636, 65695, 65755, 65814, 65873, 65933, 65993, 66052, 66112, 66171,
    66231, 66291, 66351, 66411, 66471, 66531, 66591, 66651, 66711, 66771, 66832, 66892,
    66952, 67013, 67073, 67134, 67195, 67255, 67316, 67377, 67438, 67498, 67559, 67620,
    67681, 67743, 67804, 67865, 67926, 67988, 68049, 68110, 68172, 68233, 68295, 68357,
    68418, 68480, 68542, 68604, 68666, 68728, 68790, 68852, 68914, 68976, 69039, 69101,
    69163, 69226, 69288, 69351, 69414, 69476, 69539, 69602, 69665, 69728, 69791, 69854,
    69917, 69980, 70043, 70106, 70169, 70233, 70296, 70360, 70423, 70487, 70551, 70614,
    70678, 70742, 70806, 70870, 70934, 70998, 71062, 71126, 71190, 71254, 71319, 71383,
    71448, 71512, 71577, 71641, 71706, 71771, 71836, 71900, 71965, 72030, 72095, 72160,
    72226, 72291, 72356, 72421, 72487, 72552, 72618, 72683, 72749, 72815, 72880, 72946,
    73012, 73078, 73144, 73210, 73276, 73342, 73409, 73475, 73541, 73608, 73674, 73741,
    73807, 73874, 73941, 74007, 74074, 74141, 74208, 74275, 74342, 74409, 74476, 74544,
    74611, 74678, 74746, 74813, 74881, 74948, 75016, 75084, 75152, 75219, 75287, 75355,
    75423, 75491, 75560, 75628, 75696, 75764, 75833, 75901, 75970, 76038, 76107, 76176,
    76245, 76313, 76382, 76451, 76520, 76589, 76659, 76728, 76797, 76866, 76936, 77005,
    77075, 77144, 77214, 77284, 77354, 77423, 77493, 77563, 77633, 77703, 77774, 77844,
    77914, 77985, 78055, 78125, 78196, 78267, 78337, 78408, 78479, 78550, 78621, 78692,
    78763, 78834, 78905, 78976, 79047, 79119, 79190, 79262, 79333, 79405, 79477, 79548,
    79620, 79692, 79764, 79836, 79908, 79980, 80053, 80125, 80197, 80270, 80342, 80415,
    80487, 80560, 80633, 80705, 80778, 80851, 80924, 80997, 81071, 81144, 81217, 81290,
    81364, 81437, 81511, 81584, 81658, 81732, 81806, 81879, 81953, 82027, 82101, 82176,
    82250, 82324, 82398, 82473, 82547, 82622, 82696, 82771, 82846, 82921, 82995, 83070,
];


/// Map YM2151 KC note nibble (0..15, with gaps at 3, 7, 11, 15) to semitone 0..11.
const NOTE_TO_SEMI: [usize; 16] = [0, 1, 2, 2, 3, 4, 5, 5, 6, 7, 8, 8, 9, 10, 11, 11];

/// DT1 fine detune increments (in 20-bit phase units at 62,500 Hz) indexed by
/// `[dt1_mag (0..3)][keycode (0..31)]`. Bit 2 of DT1 negates the value.
const DT1_TABLE: [[i32; 32]; 4] = [
    [0; 32],
    [
        0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2,
        2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 8, 8, 8,
    ],
    [
        1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5,
        5, 6, 6, 7, 8, 8, 9, 10, 11, 12, 13, 14, 16, 16, 16, 16,
    ],
    [
        2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7,
        8, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 20, 22, 22, 22, 22,
    ],
];

/// DT2 coarse detune offset in 1/64-semitone units (0, +600, +781, +950 cents).
const DT2_ADD: [u32; 4] = [0, 384, 500, 608];

/// Standard Yamaha envelope generator increment patterns (rate 0..63).
#[cfg_attr(target_arch = "xtensa", link_section = ".data")]
static EG_INC: [[u8; 8]; 19] = [
    [0, 1, 0, 1, 0, 1, 0, 1],
    [0, 1, 0, 1, 1, 1, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1],
    [0, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 1, 1, 1, 1, 1],
    [1, 1, 1, 2, 1, 1, 1, 2],
    [1, 2, 1, 2, 1, 2, 1, 2],
    [1, 2, 2, 2, 1, 2, 2, 2],
    [2, 2, 2, 2, 2, 2, 2, 2],
    [2, 2, 2, 4, 2, 2, 2, 4],
    [2, 4, 2, 4, 2, 4, 2, 4],
    [2, 4, 4, 4, 2, 4, 4, 4],
    [4, 4, 4, 4, 4, 4, 4, 4],
    [4, 4, 4, 8, 4, 4, 4, 8],
    [4, 8, 4, 8, 4, 8, 4, 8],
    [4, 8, 8, 8, 4, 8, 8, 8],
    [8, 8, 8, 8, 8, 8, 8, 8],
    [0, 0, 0, 0, 0, 0, 0, 0],
    [1, 1, 1, 1, 1, 1, 1, 1],
];

#[cfg_attr(target_arch = "xtensa", link_section = ".data")]
static EG_RATE_SELECT: [u8; 64] = [
    17, 17, 17, 17,
    0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3,
    0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3,
    0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3,
    4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 16, 16, 16,
];

#[cfg_attr(target_arch = "xtensa", link_section = ".data")]
static EG_RATE_SHIFT: [u8; 64] = [
    11, 11, 11, 11,
    11, 11, 11, 11, 10, 10, 10, 10, 9, 9, 9, 9, 8, 8, 8, 8,
    7, 7, 7, 7, 6, 6, 6, 6, 5, 5, 5, 5, 4, 4, 4, 4,
    3, 3, 3, 3, 2, 2, 2, 2, 1, 1, 1, 1,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// AM sensitivity right-shift table (AMS 0..3).
const AMS_SHIFT: [u8; 4] = [8, 2, 1, 0];

/// PM depth scale table (PMS 0..7) in 1/64-semitone peak units (approx).
const PMS_SCALE: [i32; 8] = [0, 1, 2, 4, 8, 16, 32, 64];

/// Envelope phase.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EgState {
    Off,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Clone, Copy)]
struct Operator {
    phase: u32,
    phase_inc: u32,
    phase_inc_scaled: u32,
    eg_state: EgState,
    eg_level: u32,
    /// Total level attenuation (`tl << 3`, 0..1016).
    tl: u32,
    dt1: u8,
    mul: u8,
    ks: u8,
    ar: u8,
    d1r: u8,
    d2r: u8,
    d1l: u32,
    rr: u8,
    dt2: u8,
    ams_en: bool,
    key_on: bool,
    keycode: u8,
}

impl Operator {
    const fn new() -> Self {
        Operator {
            phase: 0,
            phase_inc: 0,
            phase_inc_scaled: 0,
            eg_state: EgState::Off,
            eg_level: ENV_MAX,
            tl: 0x3F8,
            dt1: 0,
            mul: 1,
            ks: 0,
            ar: 0,
            d1r: 0,
            d2r: 0,
            d1l: 0x3E0,
            rr: 0,
            dt2: 0,
            ams_en: false,
            key_on: false,
            keycode: 0,
        }
    }

    #[inline]
    fn eff_rate(&self, base: u8) -> usize {
        if base == 0 {
            return 0;
        }
        let ksr = (self.keycode >> (3 - self.ks)) as usize;
        ((base as usize) * 2 + ksr).min(63)
    }

    /// How fast the envelope moves now; 0: not at all.
    #[inline]
    fn rate(&self) -> usize {
        match self.eg_state {
            EgState::Off => 0,
            EgState::Attack => self.eff_rate(self.ar),
            EgState::Decay => self.eff_rate(self.d1r),
            EgState::Sustain => self.eff_rate(self.d2r),
            EgState::Release => self.eff_rate((self.rr << 1) | 1),
        }
    }

    /// One tick of the envelope generator.
    #[inline]
    fn step_eg(&mut self, eg_cnt: u32) {
        let rate = self.rate();
        let shift = EG_RATE_SHIFT[rate];
        if (eg_cnt & ((1u32 << shift) - 1)) != 0 {
            return;
        }
        let sel = ((eg_cnt >> shift) & 7) as usize;
        let inc = EG_INC[EG_RATE_SELECT[rate] as usize][sel] as u32;
        if inc == 0 {
            return;
        }
        match self.eg_state {
            EgState::Attack => {
                if rate >= 62 {
                    self.eg_level = 0;
                    self.eg_state = EgState::Decay;
                } else {
                    // Attack decreases attenuation toward 0.
                    let dec = ((self.eg_level * inc) >> 4) + 1;
                    self.eg_level = self.eg_level.saturating_sub(dec);
                    if self.eg_level == 0 {
                        self.eg_state = EgState::Decay;
                    }
                }
            }
            EgState::Decay => {
                self.eg_level = (self.eg_level + inc).min(ENV_MAX);
                if self.eg_level >= self.d1l {
                    self.eg_state = EgState::Sustain;
                }
                if self.eg_level >= ENV_MAX {
                    self.eg_state = EgState::Off;
                }
            }
            EgState::Sustain | EgState::Release => {
                self.eg_level = (self.eg_level + inc).min(ENV_MAX);
                if self.eg_level >= ENV_MAX {
                    self.eg_state = EgState::Off;
                }
            }
            EgState::Off => {}
        }
    }
}

#[inline(always)]
fn att_to_linear(att: u32) -> i32 {
    let shift = att >> 8;
    if shift >= 13 {
        return 0;
    }
    EXP4_TABLE[(att & 0xFF) as usize] as i32 >> shift
}

#[derive(Clone, Copy)]
struct Channel {
    /// Physical slots: `[M1 (+0x00), M2 (+0x08), C1 (+0x10), C2 (+0x18)]`.
    ops: [Operator; 4],
    kc: u8,
    kf: u8,
    con: u8,
    fl: u8,
    pan_l: bool,
    pan_r: bool,
    pms: u8,
    ams: u8,
    /// The last two samples of M1.
    fb: (i32, i32),
    /// Bitmask of operators (0..3) whose `eg_state != EgState::Off`.
    active_mask: u8,
}

impl Channel {
    const fn new() -> Self {
        Channel {
            ops: [Operator::new(); 4],
            kc: 0,
            kf: 0,
            con: 0,
            fl: 0,
            pan_l: true,
            pan_r: true,
            pms: 0,
            ams: 0,
            fb: (0, 0),
            active_mask: 0,
        }
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn update_phase_inc(&mut self, pm_delta_kf: i32, phase_scale_q16: u32) {
        let oct = ((self.kc >> 4) & 7) as u32;
        let semi = NOTE_TO_SEMI[(self.kc & 0x0F) as usize];
        let base_kf = (semi as i32) * 64 + ((self.kf >> 2) as i32) + pm_delta_kf;
        let keycode = ((oct as u8) << 2) | (self.kc & 0x0F).min(12) / 4;
        for op in self.ops.iter_mut() {
            op.keycode = keycode.min(31);
            let mut total_kf = base_kf + DT2_ADD[op.dt2 as usize] as i32;
            let mut eff_oct = oct as i32;
            while total_kf < 0 {
                total_kf += 768;
                eff_oct -= 1;
            }
            while total_kf >= 768 {
                total_kf -= 768;
                eff_oct += 1;
            }
            let step7 = KC_KF_STEP_OCT7[total_kf as usize];
            let mut step = if eff_oct >= 7 {
                step7 << (eff_oct - 7).min(3)
            } else if eff_oct >= 0 {
                step7 >> (7 - eff_oct)
            } else {
                0
            };
            let dt1_mag = (op.dt1 & 3) as usize;
            let dt1 = DT1_TABLE[dt1_mag][op.keycode as usize];
            if op.dt1 & 4 != 0 {
                step = step.wrapping_sub(dt1 as u32);
            } else {
                step = step.wrapping_add(dt1 as u32);
            }
            step &= 0x0001_FFFF;
            let mul = op.mul as u32;
            op.phase_inc = if mul == 0 { step >> 1 } else { step.wrapping_mul(mul) };
            op.phase_inc_scaled = (((op.phase_inc as u64) * (phase_scale_q16 as u64)) >> 16) as u32;
        }
    }
}

/// Pure-integer YM2151 (OPM) 8-channel FM synthesizer.
#[derive(Clone)]
pub struct OpmSynth {
    sample_rate: u32,
    phase_scale_q16: u32,
    ch: [Channel; 8],
    /// Ratio accumulator to clock native 62,500 Hz ticks (EG/LFO/noise) at `sample_rate`.
    tick_acc: u32,
    eg_div: u32,
    eg_cnt: u32,
    /// Noise generator (`$0F`: bit 7 enable, bits 4..0 freq).
    noise_en: bool,
    noise_freq: u8,
    noise_cnt: u32,
    noise_lfsr: u32,
    /// LFO state (`$18` LFRQ, `$19` AMD/PMD, `$1B` waveform).
    lfo_freq: u8,
    lfo_amd: u8,
    lfo_pmd: u8,
    lfo_wf: u8,
    lfo_acc: u32,
    lfo_phase: u8,
    lfo_noise: u8,
    lfo_lfsr: u32,
}

impl OpmSynth {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1);
        let phase_scale_q16 = (((NATIVE_RATE << 16) + (sr as u64 / 2)) / sr as u64) as u32;
        OpmSynth {
            sample_rate: sr,
            phase_scale_q16,
            ch: [Channel::new(); 8],
            tick_acc: 0,
            eg_div: 0,
            eg_cnt: 0,
            noise_en: false,
            noise_freq: 0,
            noise_cnt: 0,
            noise_lfsr: 1,
            lfo_freq: 0,
            lfo_amd: 0,
            lfo_pmd: 0,
            lfo_wf: 0,
            lfo_acc: 0,
            lfo_phase: 0,
            lfo_noise: 0,
            lfo_lfsr: 1,
        }
    }

    pub fn load_regs(&mut self, regs: &[u8; 256]) {
        for addr in 0x0Fu8..=0xFFu8 {
            if addr == 0x14 {
                continue;
            }
            self.write_reg(addr, regs[addr as usize]);
        }
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn write_reg(&mut self, addr: u8, v: u8) {
        match addr {
            0x01 => {
                if v & 2 != 0 {
                    self.lfo_acc = 0;
                    self.lfo_phase = 0;
                }
            }
            0x08 => {
                let c = (v & 7) as usize;
                let ch = &mut self.ch[c];
                // Bits 3, 4, 5, 6 = M1 (slot 0), M2 (slot 1), C1 (slot 2), C2 (slot 3).
                for s in 0..4 {
                    let on = (v & (1 << (3 + s))) != 0;
                    let op = &mut ch.ops[s];
                    if on && !op.key_on {
                        op.key_on = true;
                        op.phase = 0;
                        op.eg_state = EgState::Attack;
                        ch.active_mask |= 1 << s;
                        if op.eff_rate(op.ar) >= 62 {
                            op.eg_level = 0;
                            op.eg_state = EgState::Decay;
                        }
                        if s == 0 {
                            ch.fb = (0, 0);
                        }
                    } else if !on && op.key_on {
                        op.key_on = false;
                        if op.eg_state != EgState::Off {
                            op.eg_state = EgState::Release;
                        }
                    }
                }
            }
            0x0F => {
                self.noise_en = (v & 0x80) != 0;
                self.noise_freq = v & 0x1F;
            }
            0x18 => self.lfo_freq = v,
            0x19 => {
                if v & 0x80 != 0 {
                    self.lfo_pmd = v & 0x7F;
                } else {
                    self.lfo_amd = v & 0x7F;
                }
            }
            0x1B => self.lfo_wf = v & 3,
            0x20..=0x27 => {
                let ch = &mut self.ch[(addr & 7) as usize];
                ch.con = v & 7;
                ch.fl = (v >> 3) & 7;
                ch.pan_l = (v & 0x40) != 0;
                ch.pan_r = (v & 0x80) != 0;
            }
            0x28..=0x2F => {
                let ch = &mut self.ch[(addr & 7) as usize];
                ch.kc = v & 0x7F;
                ch.update_phase_inc(0, self.phase_scale_q16);
            }
            0x30..=0x37 => {
                let ch = &mut self.ch[(addr & 7) as usize];
                ch.kf = v & 0xFC;
                ch.update_phase_inc(0, self.phase_scale_q16);
            }
            0x38..=0x3F => {
                let ch = &mut self.ch[(addr & 7) as usize];
                ch.ams = v & 3;
                ch.pms = (v >> 4) & 7;
            }
            0x40..=0x5F => {
                let c = (addr & 7) as usize;
                let s = ((addr - 0x40) >> 3) as usize;
                let ch = &mut self.ch[c];
                ch.ops[s].mul = v & 0x0F;
                ch.ops[s].dt1 = (v >> 4) & 7;
                ch.update_phase_inc(0, self.phase_scale_q16);
            }
            0x60..=0x7F => {
                let c = (addr & 7) as usize;
                let s = ((addr - 0x60) >> 3) as usize;
                self.ch[c].ops[s].tl = ((v & 0x7F) as u32) << 3;
            }
            0x80..=0x9F => {
                let c = (addr & 7) as usize;
                let s = ((addr - 0x80) >> 3) as usize;
                let op = &mut self.ch[c].ops[s];
                op.ar = v & 0x1F;
                op.ks = (v >> 6) & 3;
            }
            0xA0..=0xBF => {
                let c = (addr & 7) as usize;
                let s = ((addr - 0xA0) >> 3) as usize;
                let op = &mut self.ch[c].ops[s];
                op.d1r = v & 0x1F;
                op.ams_en = (v & 0x80) != 0;
            }
            0xC0..=0xDF => {
                let c = (addr & 7) as usize;
                let s = ((addr - 0xC0) >> 3) as usize;
                let ch = &mut self.ch[c];
                ch.ops[s].d2r = v & 0x1F;
                ch.ops[s].dt2 = (v >> 6) & 3;
                ch.update_phase_inc(0, self.phase_scale_q16);
            }
            0xE0..=0xFF => {
                let c = (addr & 7) as usize;
                let s = ((addr - 0xE0) >> 3) as usize;
                let op = &mut self.ch[c].ops[s];
                op.rr = v & 0x0F;
                let sl = (v >> 4) & 0x0F;
                op.d1l = if sl == 15 { 31u32 << 5 } else { (sl as u32) << 5 };
            }
            _ => {}
        }
    }

    /// One tick of the chip's own clock. `true`: the envelopes move.
    #[inline]
    fn tick_native(&mut self) -> bool {
        // LFO update (approximate YM2151 LFRQ cadence; skip when both depths are 0).
        if self.lfo_amd != 0 || self.lfo_pmd != 0 {
            let lfo_step = (16u32 | ((self.lfo_freq & 0x0F) as u32)) << ((self.lfo_freq >> 4) as u32);
            self.lfo_acc = self.lfo_acc.wrapping_add(lfo_step);
            if self.lfo_acc >= 0x10_0000 {
                self.lfo_acc -= 0x10_0000;
                self.lfo_phase = self.lfo_phase.wrapping_add(1);
                let b = ((self.lfo_lfsr ^ (self.lfo_lfsr >> 1)) & 1) as u32;
                self.lfo_lfsr = (self.lfo_lfsr >> 1) | (b << 15);
                self.lfo_noise = (self.lfo_lfsr & 0xFF) as u8;
            }
        }

        // Noise generator update (skip when noise is disabled).
        if self.noise_en {
            self.noise_cnt += 1;
            let noise_period = (32u32 - self.noise_freq as u32).max(1);
            if self.noise_cnt >= noise_period {
                self.noise_cnt = 0;
                let bit = (self.noise_lfsr ^ (self.noise_lfsr >> 3)) & 1;
                self.noise_lfsr = (self.noise_lfsr >> 1) | (bit << 16);
            }
        }

        // Envelope generator ticks every 3 native samples (~20.8 kHz).
        self.eg_div += 1;
        if self.eg_div >= 3 {
            self.eg_div = 0;
            self.eg_cnt = self.eg_cnt.wrapping_add(1);
            return true;
        }
        false
    }

    #[inline]
    fn lfo_am_pm(&self) -> (u32, i32) {
        let p = self.lfo_phase;
        let (am_raw, pm_raw): (u32, i32) = match self.lfo_wf {
            0 => (p as u32, p as i8 as i32),
            1 => {
                if p < 128 { (255, 127) } else { (0, -128) }
            }
            2 => {
                let am = if p < 128 { (p as u32) * 2 } else { ((255 - p) as u32) * 2 };
                let pm = (am as i32) - 128;
                (am, pm)
            }
            _ => (self.lfo_noise as u32, (self.lfo_noise as i32) - 128),
        };
        let am = (am_raw * self.lfo_amd as u32) >> 7;
        let pm = (pm_raw * self.lfo_pmd as i32) >> 7;
        (am, pm)
    }

    /// Generate `l.len()` samples for the left and the right side, at most
    /// `BLOCK`. No register changes meanwhile, so that every operator can do
    /// all of them in one go: that needs far fewer instructions than sample by
    /// sample, with the same result.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn run(&mut self, l: &mut [i32], r: &mut [i32]) {
        let n = l.len().min(r.len()).min(BLOCK);
        let mut ticks = Ticks { count: 0, first: self.eg_cnt.wrapping_add(1), at: [0; BLOCK] };
        let mut noise = 0u32;
        // Where the LFO takes its next value, and which one.
        let lfo = self.lfo_amd != 0 || self.lfo_pmd != 0;
        let mut waves = [(0u8, 0u32, 0i32); BLOCK];
        let mut n_waves = 0;
        let mut phase = !self.lfo_phase;
        for i in 0..n {
            self.tick_acc += NATIVE_RATE as u32;
            while self.tick_acc >= self.sample_rate {
                self.tick_acc -= self.sample_rate;
                if self.tick_native() {
                    ticks.at[ticks.count & (BLOCK - 1)] = i as u8;
                    ticks.count += 1;
                }
            }
            noise |= (self.noise_lfsr & 1) << i;
            if lfo && (i == 0 || phase != self.lfo_phase) {
                phase = self.lfo_phase;
                let (am, pm) = self.lfo_am_pm();
                waves[n_waves & (BLOCK - 1)] = (i as u8, am, pm);
                n_waves += 1;
            }
        }
        // Both sides, only the left one, only the right one.
        let mut mix = [[0i32; BLOCK]; 3];
        for ci in 0..8 {
            let ch = &mut self.ch[ci];
            if ch.active_mask == 0 {
                continue;
            }
            let noise = if ci == 7 && self.noise_en { Some(noise) } else { None };
            if n_waves == 0 || (ch.ams == 0 && ch.pms == 0) {
                ch.run(0, n, 0, 0, &ticks, noise, &mut mix);
                continue;
            }
            for w in 0..n_waves {
                let to = if w + 1 < n_waves { waves[(w + 1) & (BLOCK - 1)].0 as usize } else { n };
                let (from, am, pm) = waves[w & (BLOCK - 1)];
                ch.run(from as usize, to, am, pm, &ticks, noise, &mut mix);
            }
        }
        // Scale down nicely so 8 full channels leave headroom for ADPCM.
        let [both, left, right] = &mix;
        for (((l, r), b), (x, y)) in l.iter_mut().zip(r.iter_mut()).zip(both).zip(left.iter().zip(right)) {
            *l = (*b + *x) >> 2;
            *r = (*b + *y) >> 2;
        }
    }
}

/// Most samples that `OpmSynth::run` makes at once.
pub const BLOCK: usize = 32;
type Block = [i32; BLOCK];

/// The ticks of the envelope generators during a block: before which sample.
struct Ticks {
    count: usize,
    /// The counter's value at the first one.
    first: u32,
    at: [u8; BLOCK],
}

/// One sample: `p` counts 1024 steps per turn, `base` is the attenuation
/// without the sine.
#[inline(always)]
fn sine(p: u32, base: u32) -> i32 {
    let half = 0u32.wrapping_sub((p >> 8) & 1);
    let att = LOG_SIN_TABLE[((p ^ half) & 0xFF) as usize] as u32 + base;
    let lin = (EXP4_TABLE[(att & 0xFF) as usize] as u32 >> ((att >> 8) & 31)) as i32;
    let sign = 0i32.wrapping_sub(((p >> 9) & 1) as i32);
    (lin ^ sign) - sign
}

/// Whatever is silent gets an attenuation that shifts everything away,
/// whatever the sine adds.
#[inline(always)]
fn base_of(env: u32) -> u32 {
    if env >= ENV_OFF_THRESH {
        SILENT
    } else {
        env << 2
    }
}
const SILENT: u32 = 16 << 8;

/// An operator that nothing bends. All of these return the phase at the end.
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
#[inline(never)]
fn wave_plain(mut phase: u32, inc: u32, base: u32, out: &mut [i32]) -> u32 {
    for d in out.iter_mut() {
        phase = phase.wrapping_add(inc);
        *d += sine(phase >> 10, base);
    }
    phase
}

/// `mods` bends the phase.
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
#[inline(never)]
fn wave_bent(mut phase: u32, inc: u32, base: u32, mods: &[i32], out: &mut [i32]) -> u32 {
    for (d, m) in out.iter_mut().zip(mods) {
        phase = phase.wrapping_add(inc);
        *d += sine((phase >> 10).wrapping_add((*m >> 1) as u32), base);
    }
    phase
}

/// Its own last two samples do.
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
#[inline(never)]
fn wave_feedback(mut phase: u32, inc: u32, base: u32, shift: u32, fb: &mut (i32, i32), out: &mut [i32]) -> u32 {
    let (mut a, mut b) = *fb;
    for d in out.iter_mut() {
        phase = phase.wrapping_add(inc);
        let v = sine((phase >> 10).wrapping_add(((a + b) >> shift) as u32), base);
        a = b;
        b = v;
        *d += v;
    }
    *fb = (a, b);
    phase
}

/// What bends the phase of an operator.
enum By<'a> {
    Nothing,
    Other(&'a Block),
    /// Itself: how far the sum of its last two samples is shifted.
    Own(u32, &'a mut (i32, i32)),
    /// Noise instead of a sine: one bit per sample.
    Noise(u32),
}

/// What all operators of a channel have in common.
#[derive(Clone, Copy)]
struct Span<'a> {
    from: usize,
    to: usize,
    am: u32,
    pm: i32,
    ticks: &'a Ticks,
}

impl Operator {
    /// Add the samples `from..to` of a block to `out`.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    #[inline(never)]
    fn run(&mut self, s: &Span, mut by: By, out: &mut Block) {
        let am = if self.ams_en { s.am } else { 0 };
        let mut inc = self.phase_inc_scaled;
        if s.pm != 0 {
            let i = inc as i32;
            inc = (i + (((i as i64) * (s.pm as i64)) >> 10) as i32).max(0) as u32;
        }
        let ticks = s.ticks;
        let to = s.to.min(BLOCK);
        let mut i = s.from.min(to);
        let mut tick = 0;
        while tick < ticks.count && (ticks.at[tick & (BLOCK - 1)] as usize) < i {
            tick += 1;
        }
        loop {
            // Up to the next tick at which this envelope moves.
            let rate = self.rate();
            let mut until = to;
            if rate == 0 {
                tick = ticks.count;
            } else {
                let low = (1u32 << EG_RATE_SHIFT[rate & 63]) - 1;
                let count = ticks.first.wrapping_add(tick as u32);
                tick += (count.wrapping_neg() & low) as usize;
                if tick < ticks.count {
                    until = (ticks.at[tick & (BLOCK - 1)] as usize).min(to);
                }
            }
            if until > i {
                let base = base_of(self.eg_level + self.tl + am);
                let out = &mut out[i..until];
                let p = self.phase;
                self.phase = match &mut by {
                    By::Own(shift, fb) => wave_feedback(p, inc, base, *shift, fb, out),
                    // Nothing to hear.
                    _ if base == SILENT => p.wrapping_add(inc.wrapping_mul((until - i) as u32)),
                    By::Nothing => wave_plain(p, inc, base, out),
                    By::Other(m) => wave_bent(p, inc, base, &m[i..until], out),
                    By::Noise(bits) => {
                        let v = att_to_linear(base);
                        for (k, d) in out.iter_mut().enumerate() {
                            *d += if *bits >> (i + k) & 1 != 0 { v } else { -v };
                        }
                        p.wrapping_add(inc.wrapping_mul((until - i) as u32))
                    }
                };
                i = until;
            }
            if i >= to {
                break;
            }
            self.step_eg(ticks.first.wrapping_add(tick as u32));
            tick += 1;
        }
    }
}

impl Channel {
    /// Add the samples `from..to` of a block to `mix`.
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    #[inline(never)]
    fn run(&mut self, from: usize, to: usize, am: u32, pm: i32, ticks: &Ticks, noise: Option<u32>, mix: &mut [Block; 3]) {
        let am = if self.ams != 0 { (am >> AMS_SHIFT[self.ams as usize & 3]) << 2 } else { 0 };
        let pm = if self.pms != 0 { (pm * PMS_SCALE[self.pms as usize & 7]) >> 7 } else { 0 };
        let s = &Span { from, to, am, pm, ticks };
        let mut unheard = [0i32; BLOCK];
        let out = match (self.pan_l, self.pan_r) {
            (true, true) => &mut mix[0],
            (true, false) => &mut mix[1],
            (false, true) => &mut mix[2],
            _ => &mut unheard,
        };
        // Logical order: M1 (slot 0) -> C1 (slot 2) -> M2 (slot 1) -> C2 (slot 3).
        let (mut a, mut b, mut c) = ([0i32; BLOCK], [0i32; BLOCK], [0i32; BLOCK]);
        let [m1, m2, c1, c2] = &mut self.ops;
        let con = self.con;
        // One shift more: a modulator counts half.
        let own = if self.fl != 0 { By::Own(11 - self.fl as u32, &mut self.fb) } else { By::Nothing };
        m1.run(s, own, &mut a);
        // Everything below adds up: M1 goes into what it is mixed with first.
        match con {
            1 => b = a,
            2 => c = a,
            7 => {
                for (x, y) in out[from..to].iter_mut().zip(&a[from..to]) {
                    *x += *y;
                }
            }
            _ => {}
        }
        let by_m1 = matches!(con, 0 | 3 | 4 | 5 | 6);
        let by = if by_m1 { By::Other(&a) } else { By::Nothing };
        match con {
            0..=2 => {
                c1.run(s, by, &mut b);
                m2.run(s, By::Other(&b), &mut c);
            }
            3 => {
                c1.run(s, by, &mut c);
                m2.run(s, By::Nothing, &mut c);
            }
            4 => {
                c1.run(s, by, out);
                m2.run(s, By::Nothing, &mut c);
            }
            _ => {
                c1.run(s, by, out);
                m2.run(s, if con == 5 { By::Other(&a) } else { By::Nothing }, out);
            }
        }
        let by = match (noise, con) {
            (Some(bits), _) => By::Noise(bits),
            (_, 0..=4) => By::Other(&c),
            (_, 5) => By::Other(&a),
            _ => By::Nothing,
        };
        c2.run(s, by, out);
        self.active_mask = 0;
        for (k, op) in self.ops.iter().enumerate() {
            if op.eg_state != EgState::Off {
                self.active_mask |= 1 << k;
            }
        }
    }
}

/// YM2151 (OPM) register state, timers A/B, IRQ output, and optional write queue.
#[derive(Clone)]
pub struct Opm {
    pub regs: [u8; 256],
    addr: u8,
    status: u8,
    /// Next timeout of timers A and B (CPU cycles), if running.
    ta_at: Option<u64>,
    tb_at: Option<u64>,
    pub irq_changed: bool,
    /// Register writes since start (for the sound engine / debugging).
    pub writes: u64,
    pub keyon_count: u64,
    pub audio_enabled: bool,
    /// Timestamped register writes recorded while `audio_enabled` is true.
    pub reg_events: Vec<(u64, u8, u8)>,
}

impl Opm {
    pub fn new() -> Self {
        Opm {
            regs: [0; 256],
            addr: 0,
            status: 0,
            ta_at: None,
            tb_at: None,
            irq_changed: true,
            writes: 0,
            keyon_count: 0,
            audio_enabled: false,
            reg_events: Vec::new(),
        }
    }

    fn ta_period(&self) -> u64 {
        let na = ((self.regs[0x10] as u64) << 2) | (self.regs[0x11] as u64 & 3);
        // 64 * (1024 - NA) clocks at 4 MHz = 160 CPU cycles per unit.
        160 * (1024 - na)
    }
    fn tb_period(&self) -> u64 {
        let nb = self.regs[0x12] as u64;
        2560 * (256 - nb)
    }

    pub fn irq(&self) -> bool {
        let en = (self.regs[0x14] >> 2) & 3;
        self.status & en != 0
    }

    pub fn next_event(&self) -> u64 {
        let a = self.ta_at.unwrap_or(u64::MAX);
        let b = self.tb_at.unwrap_or(u64::MAX);
        a.min(b)
    }

    pub fn advance(&mut self, now: u64) {
        if let Some(t) = self.ta_at {
            if t <= now {
                let p = self.ta_period();
                let n = (now - t) / p + 1;
                self.ta_at = Some(t + n * p);
                if self.status & 1 == 0 {
                    self.status |= 1;
                    self.irq_changed = true;
                }
            }
        }
        if let Some(t) = self.tb_at {
            if t <= now {
                let p = self.tb_period();
                let n = (now - t) / p + 1;
                self.tb_at = Some(t + n * p);
                if self.status & 2 == 0 {
                    self.status |= 2;
                    self.irq_changed = true;
                }
            }
        }
    }

    #[inline(always)]
    pub fn addr_reg(&self) -> u8 {
        self.addr
    }

    #[inline(always)]
    pub fn status_fast(&self) -> u8 {
        self.status
    }

    /// Read: $E90003 is the status register (bit7 busy, bits 1-0 timer flags).
    pub fn read(&mut self, reg: u32) -> u8 {
        if reg == 1 {
            self.status
        } else {
            0xFF
        }
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn write(&mut self, reg: u32, v: u8, now: u64) {
        if reg == 0 {
            self.addr = v;
            return;
        }
        if reg != 1 {
            return;
        }
        self.writes += 1;
        let a = self.addr as usize;
        if self.addr == 0x08 && (v & 0x78) != 0 {
            self.keyon_count += 1;
        }
        if self.audio_enabled {
            self.reg_events.push((now, self.addr, v));
        }
        self.regs[a] = v;
        if a == 0x14 {
            if v & 0x10 != 0 {
                self.status &= !1;
            }
            if v & 0x20 != 0 {
                self.status &= !2;
            }
            self.ta_at = if v & 0x01 != 0 { self.ta_at.or(Some(now + self.ta_period())) } else { None };
            self.tb_at = if v & 0x02 != 0 { self.tb_at.or(Some(now + self.tb_period())) } else { None };
            self.irq_changed = true;
        }
    }

    /// CT1: ADPCM clock select (true = 4 MHz).
    pub fn ct1(&self) -> bool {
        self.regs[0x1B] & 0x40 != 0
    }
}

impl Default for Opm {
    fn default() -> Self {
        Self::new()
    }
}
