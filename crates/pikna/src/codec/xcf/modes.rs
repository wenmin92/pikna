//! 图层模式：编号 → 怎么混（`Op`）、在哪个色彩空间里混（`blend`）与合成（`space`）、怎么合成（`composite`）。
//!
//! 编号与各模式的默认设置遵循 XCF 的约定：0–22 是 GIMP 2.8 以前的老模式（`legacy`：在非线性空间里，
//! 用老公式），23 起是 2.10 的新模式（默认在线性光里合成，部分模式在感知空间里混合）。
//! 图层的属性里可以另外指定混合空间、合成空间与合成方式，盖过默认值；但有些模式的这几项是定死的
//! （GIMP 里叫“不可改”），属性里写什么都不起作用。
//! 另有几个模式 GIMP 只留给画笔与滤镜，图层身上设不上去，读文件时就是普通模式。

// 下面的默认值表里全是这几个枚举的成员，写全名太啰嗦
use Composite::{ClipToBackdrop as Clip, Union};
use Op::*;
use Space::{Lab, Linear, Perceptual};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Space {
    /// 线性光。
    Linear,
    /// 非线性：sRGB 曲线。GIMP 的“按配置文件的非线性”（编号 2）与“感知”（编号 4）都落在这里：
    /// 带 sRGB 曲线的图像里本来就是一回事；线性精度的图像没有自己的配置文件，实测前者也是 sRGB 曲线。
    Perceptual,
    /// CIE Lab（只作混合空间用）。
    Lab,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Composite {
    /// 结果覆盖图层与背景两者的范围。
    Union,
    /// 只在有背景的地方起作用。
    ClipToBackdrop,
    /// 只在有图层的地方起作用。
    ClipToLayer,
    /// 只留两者重叠的部分。
    Intersection,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Op {
    Normal,
    Dissolve,
    Multiply,
    Screen,
    Overlay,
    Difference,
    Addition,
    Subtract,
    DarkenOnly,
    LightenOnly,
    HsvHue,
    HsvSaturation,
    HslColor,
    HsvValue,
    Divide,
    Dodge,
    Burn,
    HardLight,
    SoftLight,
    GrainExtract,
    GrainMerge,
    VividLight,
    PinLight,
    LinearLight,
    HardMix,
    Exclusion,
    LinearBurn,
    LumaDarkenOnly,
    LumaLightenOnly,
    Luminance,
    LchHue,
    LchChroma,
    LchColor,
    LchLightness,
    /// 颜色擦除：把图层的颜色当底色，从背景里擦掉能归到它上面的成分。
    ColorErase,
    /// 擦除：图层的不透明度从背景里扣掉。
    Erase,
    /// 合并：图层顶替背景，不透明度不叠加。
    Merge,
    /// 拆分：背景与图层的不透明度相减，谁多留谁的颜色。
    Split,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spec {
    pub op: Op,
    /// 老模式：用老公式，且整个合成按“在非线性空间里”做。
    pub legacy: bool,
    pub blend: Space,
    pub space: Space,
    pub composite: Composite,
    /// 组图层的“穿透”：组里的图层直接叠到组下面的内容上。
    pub pass_through: bool,
}

impl Spec {
    /// 最底下的图层下面没有东西可混：按普通模式直接盖上去（只有“溶解”照旧）。
    pub fn bottom(self) -> Self {
        if self.op == Op::Dissolve {
            return self;
        }
        Self {
            op: Op::Normal,
            legacy: false,
            blend: Space::Linear,
            space: self.space,
            composite: Composite::Union,
            pass_through: self.pass_through,
        }
    }
}

pub(super) struct Resolved {
    pub spec: Spec,
    /// 编号不在 GIMP 3.2 认识的范围里（多半来自更新的 GIMP）：按普通模式画。
    pub unknown: bool,
}

/// XCF 里“普通”模式的编号。
pub(super) const NORMAL: u32 = 28;
/// 穿透模式的编号。
const PASS_THROUGH: u32 = 61;
/// GIMP 3.2 认识的最大编号（“反擦除”）。
const LAST: u32 = 64;

/// 这几项是定死的，图层属性盖不掉。
const BLEND: u8 = 1;
const SPACE: u8 = 2;
const COMPOSITE: u8 = 4;
/// 老模式：三项都定死。
const ALL: u8 = BLEND | SPACE | COMPOSITE;

/// 一个模式的默认做法。
struct Entry {
    op: Op,
    legacy: bool,
    blend: Space,
    composite: Composite,
    fixed: u8,
}

/// 编号 → 混合方式、老模式与否、默认混合空间、默认合成方式、哪几项定死。
fn entry(id: u32) -> Option<Entry> {
    let (op, legacy, blend, composite, fixed) = match id {
        0 => (Normal, true, Perceptual, Union, ALL),
        1 => (Dissolve, false, Linear, Union, BLEND | SPACE),
        3 => (Multiply, true, Perceptual, Clip, ALL),
        4 => (Screen, true, Perceptual, Clip, ALL),
        // 老的“叠加”其实是柔光的公式
        5 | 19 => (SoftLight, true, Perceptual, Clip, ALL),
        6 => (Difference, true, Perceptual, Clip, ALL),
        7 => (Addition, true, Perceptual, Clip, ALL),
        8 => (Subtract, true, Perceptual, Clip, ALL),
        9 => (DarkenOnly, true, Perceptual, Clip, ALL),
        10 => (LightenOnly, true, Perceptual, Clip, ALL),
        11 => (HsvHue, true, Perceptual, Clip, ALL),
        12 => (HsvSaturation, true, Perceptual, Clip, ALL),
        13 => (HslColor, true, Perceptual, Clip, ALL),
        14 => (HsvValue, true, Perceptual, Clip, ALL),
        15 => (Divide, true, Perceptual, Clip, ALL),
        16 => (Dodge, true, Perceptual, Clip, ALL),
        17 => (Burn, true, Perceptual, Clip, ALL),
        18 => (HardLight, true, Perceptual, Clip, ALL),
        20 => (GrainExtract, true, Perceptual, Clip, ALL),
        21 => (GrainMerge, true, Perceptual, Clip, ALL),
        23 => (Overlay, false, Perceptual, Clip, 0),
        24 => (LchHue, false, Lab, Clip, BLEND),
        25 => (LchChroma, false, Lab, Clip, BLEND),
        26 => (LchColor, false, Lab, Clip, BLEND),
        27 => (LchLightness, false, Lab, Clip, BLEND),
        NORMAL => (Normal, false, Linear, Union, BLEND),
        30 => (Multiply, false, Linear, Clip, 0),
        31 => (Screen, false, Perceptual, Clip, 0),
        32 => (Difference, false, Perceptual, Clip, 0),
        33 => (Addition, false, Linear, Clip, 0),
        34 => (Subtract, false, Linear, Clip, 0),
        35 => (DarkenOnly, false, Linear, Clip, BLEND),
        36 => (LightenOnly, false, Linear, Clip, BLEND),
        37 => (HsvHue, false, Perceptual, Clip, BLEND),
        38 => (HsvSaturation, false, Perceptual, Clip, BLEND),
        39 => (HslColor, false, Perceptual, Clip, BLEND),
        40 => (HsvValue, false, Perceptual, Clip, BLEND),
        41 => (Divide, false, Linear, Clip, 0),
        42 => (Dodge, false, Perceptual, Clip, 0),
        43 => (Burn, false, Perceptual, Clip, 0),
        44 => (HardLight, false, Perceptual, Clip, 0),
        45 => (SoftLight, false, Perceptual, Clip, 0),
        46 => (GrainExtract, false, Perceptual, Clip, 0),
        47 => (GrainMerge, false, Perceptual, Clip, 0),
        48 => (VividLight, false, Perceptual, Clip, 0),
        49 => (PinLight, false, Perceptual, Clip, 0),
        50 => (LinearLight, false, Perceptual, Clip, 0),
        51 => (HardMix, false, Perceptual, Clip, 0),
        52 => (Exclusion, false, Perceptual, Clip, 0),
        53 => (LinearBurn, false, Perceptual, Clip, 0),
        54 => (LumaDarkenOnly, false, Linear, Clip, 0),
        55 => (LumaLightenOnly, false, Linear, Clip, 0),
        56 => (Luminance, false, Linear, Clip, BLEND),
        57 => (ColorErase, false, Linear, Clip, 0),
        58 => (Erase, false, Linear, Clip, BLEND),
        59 => (Merge, false, Linear, Union, BLEND),
        60 => (Split, false, Linear, Clip, BLEND | SPACE),
        PASS_THROUGH => (Normal, false, Linear, Union, BLEND | COMPOSITE),
        _ => return None,
    };
    Some(Entry {
        op,
        legacy,
        blend,
        composite,
        fixed,
    })
}

/// 图层（或组）能不能用这个模式：“行为在后面”（2、29）、老的颜色擦除（22）、替换与覆盖等
/// （62–64）只给画笔与滤镜用，GIMP 读文件时拒收，图层留着普通模式；“穿透”只有组能用。
fn accepts(id: u32, group: bool) -> bool {
    match id {
        2 | 22 | 29 | 62..=64 => false,
        PASS_THROUGH => group,
        _ => id <= LAST,
    }
}

/// 属性里的色彩空间编号：1 线性、2 按配置文件的非线性、3 Lab、4 感知（2 与 4 在这里是同一种）。
fn space_of(value: i32) -> Option<Space> {
    match value.unsigned_abs() {
        1 => Some(Space::Linear),
        2 | 4 => Some(Space::Perceptual),
        3 => Some(Space::Lab),
        _ => None,
    }
}

/// 属性里的合成方式编号：1 联合、2 限于背景、3 限于图层、4 相交。
fn composite_of(value: i32) -> Option<Composite> {
    match value.unsigned_abs() {
        1 => Some(Composite::Union),
        2 => Some(Composite::ClipToBackdrop),
        3 => Some(Composite::ClipToLayer),
        4 => Some(Composite::Intersection),
        _ => None,
    }
}

/// 模式编号加上图层属性里的三项覆盖设置，得出实际用的做法。`group`：这是图层组。
pub(super) fn resolve(
    id: u32,
    group: bool,
    blend: Option<i32>,
    space: Option<i32>,
    composite: Option<i32>,
) -> Resolved {
    let unknown = id > LAST;
    // 编号超出范围的，GIMP 3.2 查不到这个模式，退回表里的第一项：老的“普通”（实测与 0 号完全一样）
    let id = if unknown {
        0
    } else if accepts(id, group) {
        id
    } else {
        NORMAL
    };
    let found = entry(id).expect("能用的编号都在表里");
    let spec = if found.legacy {
        // 老模式的空间与合成方式是定死的，属性里的设置不起作用
        Spec {
            op: found.op,
            legacy: true,
            blend: Space::Perceptual,
            space: Space::Perceptual,
            composite: found.composite,
            pass_through: false,
        }
    } else {
        let free = |bit: u8| found.fixed & bit == 0;
        let blend = blend
            .and_then(space_of)
            .filter(|_| free(BLEND))
            .unwrap_or(found.blend);
        // 合成空间不能是 Lab
        let space = match space.and_then(space_of).filter(|_| free(SPACE)) {
            Some(Space::Lab) | None => Space::Linear,
            Some(other) => other,
        };
        let composite = composite
            .and_then(composite_of)
            .filter(|_| free(COMPOSITE))
            .unwrap_or(found.composite);
        Spec {
            op: found.op,
            legacy: false,
            blend,
            space,
            composite,
            pass_through: id == PASS_THROUGH,
        }
    };
    Resolved { spec, unknown }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(id: u32) -> Resolved {
        resolve(id, false, None, None, None)
    }

    #[test]
    fn the_numbering_follows_gimp() {
        let r = plain(NORMAL);
        assert_eq!(r.spec.op, Op::Normal);
        assert_eq!(r.spec.composite, Composite::Union);
        assert!(!r.unknown && !r.spec.legacy && !r.spec.pass_through);
        let multiply = plain(30).spec;
        assert_eq!((multiply.op, multiply.blend), (Op::Multiply, Space::Linear));
        assert_eq!(multiply.composite, Composite::ClipToBackdrop);
        assert_eq!(plain(31).spec.blend, Space::Perceptual);
        assert_eq!(plain(24).spec.blend, Space::Lab);
        // 老的“叠加”与“柔光”同一个公式
        assert_eq!(plain(5).spec.op, Op::SoftLight);
        assert!(plain(5).spec.legacy);
        assert_eq!(plain(23).spec.op, Op::Overlay);
        // 擦除一族
        for (id, op) in [
            (57, Op::ColorErase),
            (58, Op::Erase),
            (59, Op::Merge),
            (60, Op::Split),
        ] {
            assert_eq!(plain(id).spec.op, op, "{id}");
        }
        assert_eq!(plain(59).spec.composite, Composite::Union);
        assert_eq!(plain(58).spec.composite, Composite::ClipToBackdrop);
    }

    #[test]
    fn properties_override_the_defaults_except_for_legacy_modes() {
        let r = resolve(30, false, Some(4), Some(2), Some(3));
        assert_eq!(r.spec.blend, Space::Perceptual);
        assert_eq!(r.spec.space, Space::Perceptual);
        assert_eq!(r.spec.composite, Composite::ClipToLayer);
        // 负数（旧文件把“自动”写成负值的情形）取绝对值，无效的值回到默认
        assert_eq!(
            resolve(30, false, Some(-4), Some(9), Some(0)).spec.blend,
            Space::Perceptual
        );
        assert_eq!(
            resolve(30, false, Some(-4), Some(9), Some(0)).spec.space,
            Space::Linear
        );
        let legacy = resolve(3, false, Some(1), Some(1), Some(4)).spec;
        assert_eq!(legacy.blend, Space::Perceptual);
        assert_eq!(legacy.composite, Composite::ClipToBackdrop);
    }

    #[test]
    fn immutable_settings_ignore_the_properties() {
        // LCH 系：混合空间定死是 Lab，合成空间与合成方式可以改
        let lch = resolve(24, false, Some(1), Some(4), Some(1)).spec;
        assert_eq!(lch.blend, Space::Lab);
        assert_eq!(lch.space, Space::Perceptual);
        assert_eq!(lch.composite, Composite::Union);
        // 拆分：混合空间与合成空间都定死
        let split = resolve(60, false, Some(4), Some(4), Some(4)).spec;
        assert_eq!((split.blend, split.space), (Space::Linear, Space::Linear));
        assert_eq!(split.composite, Composite::Intersection);
        // 穿透：合成方式定死是联合
        let pass = resolve(PASS_THROUGH, true, None, None, Some(2)).spec;
        assert!(pass.pass_through);
        assert_eq!(pass.composite, Composite::Union);
        // 溶解：两个空间定死
        assert_eq!(
            resolve(1, false, Some(4), Some(4), None).spec.space,
            Space::Linear
        );
    }

    #[test]
    fn modes_that_layers_cannot_take_become_normal() {
        // “行为在后面”、老的颜色擦除、替换、覆盖、反擦除：GIMP 拒收，图层是普通模式；不算“不认识”
        for id in [2, 22, 29, 62, 63, 64] {
            let r = plain(id);
            assert_eq!(
                (r.spec.op, r.spec.composite),
                (Op::Normal, Composite::Union),
                "{id}"
            );
            assert!(!r.unknown && !r.spec.pass_through && !r.spec.legacy, "{id}");
        }
        // 穿透只有组能用
        assert!(!plain(PASS_THROUGH).spec.pass_through);
        assert!(
            resolve(PASS_THROUGH, true, None, None, None)
                .spec
                .pass_through
        );
        // 编号超出 GIMP 3.2 的范围：GIMP 实际按 0 号（老的普通模式）画，并且说一声
        for id in [65, 100, 200, u32::MAX] {
            let r = plain(id);
            assert_eq!(r.spec, plain(0).spec, "{id}");
            assert_eq!(r.spec.op, Op::Normal, "{id}");
            assert!(r.spec.legacy && r.unknown, "{id}");
        }
        let bottom = plain(30).spec.bottom();
        assert_eq!(
            (bottom.op, bottom.composite),
            (Op::Normal, Composite::Union)
        );
        // 表里没有漏洞：任何编号、组与否都不会 panic
        for id in 0..=100 {
            for group in [false, true] {
                let _ = resolve(id, group, None, None, None);
            }
        }
    }
}
