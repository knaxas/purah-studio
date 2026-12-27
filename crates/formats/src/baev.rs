use std::collections::HashMap;

use crate::{
    Error, Result,
    bytes::Reader,
    invalid,
    text::{Doc, Kind, parse_f32, parse_int},
    tree::{Fields, Node},
};

const TYPE_NAME: &[u8] = b"Nintendo.AnimationEvent.";

pub fn is_baev(data: &[u8]) -> bool {
    data.get(0x28..0x28 + TYPE_NAME.len()) == Some(TYPE_NAME)
}

struct Array {
    start: usize,
    count: usize,
    size: usize,
}

impl Array {
    fn read(r: &Reader<'_>, at: usize, size: usize) -> Result<Self> {
        let array = Self {
            start: pointer(r, at)?,
            count: r.offset(at + 8)?,
            size: r.offset(at + 12)?,
        };
        if array.count > 0 && array.size != size {
            return invalid(format!("Unknown layout at byte {at:#x}"));
        }
        r.slice(array.start, array.count.saturating_mul(size))?;
        Ok(array)
    }

    fn items(&self) -> impl Iterator<Item = usize> {
        let (start, size) = (self.start, self.size);
        (0..self.count).map(move |i| start + i * size)
    }
}

fn pointer(r: &Reader<'_>, at: usize) -> Result<usize> {
    usize::try_from(r.u64(at)?).map_err(|_| Error::Truncated(at))
}

fn parameters(r: &Reader<'_>, at: usize) -> Result<Node> {
    let mut out = Vec::new();
    for place in Array::read(r, at, 8)?.items() {
        let at = pointer(r, place)?;
        let value = at + 8;
        out.push(match r.u32(at)? {
            0 => Node::s32(value, r.u32(value)?),
            1 => Node::f32(value, r.u32(value)?),
            3 => {
                let part = |i: usize| Ok(Node::f32(value + i * 4, r.u32(value + i * 4)?));
                Node::List(vec![part(0)?, part(1)?, part(2)?])
            }
            5 => Node::text(value, r.c_str(pointer(r, value)?)?),
            kind => Node::fixed(format!("Type {kind}")),
        });
    }
    Ok(Node::List(out))
}

pub fn read(data: &[u8]) -> Result<Node> {
    let r = Reader::little(data);
    if r.offset(8)? != data.len() || r.u32(0x100)? != 0x1_0000 {
        return invalid("This BAEV version is unknown");
    }
    let mut out = Vec::new();
    for at in Array::read(&r, 0x120, 0x18)?.items() {
        let mut animation = Fields::default();
        // die datei kennt nur den hash vom namen
        let hash = r.u32(at + 0x10)?;
        animation.add("Animation", Node::fixed(format!("{hash:#010x}")));
        animation.add("Frames", Node::fixed(r.u32(at + 0x14)?));
        let mut events = Vec::new();
        for at in Array::read(&r, at, 0x30)?.items() {
            let mut event = Fields::default();
            event.add("Name", Node::name(r.c_str(pointer(&r, at)?)?));
            let mut single = Vec::new();
            for at in Array::read(&r, at + 8, 0x18)?.items() {
                let mut one = Fields::default();
                one.add("Frame", Node::f32(at + 16, r.u32(at + 16)?));
                one.add("Values", parameters(&r, at)?);
                single.push(one.done());
            }
            event.add("Moments", Node::List(single));
            let mut held = Vec::new();
            for at in Array::read(&r, at + 0x18, 0x18)?.items() {
                let mut one = Fields::default();
                one.add("from", Node::f32(at + 16, r.u32(at + 16)?));
                one.add("to", Node::f32(at + 20, r.u32(at + 20)?));
                one.add("Values", parameters(&r, at)?);
                held.push(one.done());
            }
            event.add("Periods", Node::List(held));
            events.push(event.done());
        }
        animation.add("Events", Node::List(events));
        out.push(animation.done());
    }
    Ok(Node::Map(vec![("Animations".into(), Node::List(out))]))
}

/// Der Textbereich ist der letzte Abschnitt, also hinten anhängen und die zwei Größen anpassen.
pub fn add_text(data: &mut Vec<u8>, at: usize, text: &str) -> Result<()> {
    let r = Reader::little(data);
    let (start, size) = (r.offset(0xd4)?, r.offset(0xd8)?);
    if r.slice(0xd0, 4)? != b"BFSI" || start + size != data.len() {
        return invalid("The text area has an unknown layout");
    }
    let place = data.len();
    data.extend(text.as_bytes());
    data.push(0);
    let size = (data.len() - start) as u32;
    let total = data.len() as u32;
    data[8..12].copy_from_slice(&total.to_le_bytes());
    data[0xd8..0xdc].copy_from_slice(&size.to_le_bytes());
    data[at..at + 8].copy_from_slice(&(place as u64).to_le_bytes());
    Ok(())
}

/// Neu zusammenbauen, wenn Einträge dazukommen oder verschwinden. Die Animationen selbst bleiben.
pub fn build(old: &[u8], doc: &Doc) -> Result<Vec<u8>> {
    let r = Reader::little(old);
    let animations = Array::read(&r, 0x120, 0x18)?;
    let new = list(doc.get("Animations"))?;
    if new.len() != animations.count {
        return doc.error("Animations cannot be added or removed here");
    }
    if new.is_empty() {
        return Ok(old.to_vec());
    }
    let end = animations.start + animations.count * 0x18;
    let mut out = Writer {
        data: r.slice(0, end)?.to_vec(),
        pool: vec![0],
        known: HashMap::from([(String::new(), 0)]),
        texts: Vec::new(),
    };
    for (at, doc) in animations.items().zip(new) {
        let hash = format!("{:#010x}", r.u32(at + 0x10)?);
        let frames = r.u32(at + 0x14)?.to_string();
        for (key, value) in [("Animation", hash), ("Frames", frames)] {
            let same = |d: &Doc| matches!(&d.kind, Kind::Scalar { text, .. } if *text == value);
            if !doc.get(key).is_some_and(same) {
                return doc.error(format!("{key} must stay {value} here"));
            }
        }
        only(doc, &["Animation", "Frames", "Events"])?;
        let events = list(doc.get("Events"))?;
        let first = out.array(at, events.len(), 0x30);
        for (i, event) in events.iter().enumerate() {
            out.event(first + i * 0x30, event)?;
        }
    }
    out.done()
}

pub(crate) fn list(doc: Option<&Doc>) -> Result<&[Doc]> {
    match doc.map(|d| (&d.kind, d)) {
        None => Ok(&[]),
        Some((Kind::List(items), _)) => Ok(items),
        Some((_, d)) => d.error("A list is expected here"),
    }
}

pub(crate) fn only(doc: &Doc, names: &[&str]) -> Result<()> {
    let Kind::Map(items) = &doc.kind else {
        return doc.error("“Name: value” is expected here");
    };
    match items.iter().find(|(k, _)| !names.contains(&k.as_str())) {
        Some((key, value)) => value.error(format!("“{key}” does not exist here")),
        None => Ok(()),
    }
}

pub(crate) fn need<'a>(doc: &'a Doc, key: &str) -> Result<&'a Doc> {
    match doc.get(key) {
        Some(d) => Ok(d),
        None => doc.error(format!("“{key}” is missing")),
    }
}

struct Writer {
    data: Vec<u8>,
    pool: Vec<u8>,
    known: HashMap<String, usize>,
    texts: Vec<(usize, usize)>,
}

impl Writer {
    fn set(&mut self, at: usize, word: u32) {
        self.data[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }

    fn set_pointer(&mut self, at: usize, to: usize) {
        self.data[at..at + 8].copy_from_slice(&(to as u64).to_le_bytes());
    }

    fn array(&mut self, at: usize, count: usize, size: usize) -> usize {
        let start = self.data.len();
        self.set_pointer(at, if count == 0 { 0 } else { start });
        self.set(at + 8, count as u32);
        self.set(at + 12, if count == 0 { 0 } else { size as u32 });
        self.data.resize(start + count * size, 0);
        start
    }

    fn text(&mut self, at: usize, text: &str) {
        let place = self.known.get(text).copied().unwrap_or_else(|| {
            let place = self.pool.len();
            self.pool.extend(text.as_bytes());
            self.pool.push(0);
            self.known.insert(text.to_owned(), place);
            place
        });
        self.texts.push((at, place));
    }

    fn event(&mut self, at: usize, doc: &Doc) -> Result<()> {
        only(doc, &["Name", "Moments", "Periods"])?;
        let name = need(doc, "Name")?;
        let Kind::Scalar { text, .. } = &name.kind else {
            return name.error("A name is expected here");
        };
        let Ok(found) = EVENTS.binary_search_by(|e| e.0.cmp(text)) else {
            return name.error(format!("The game has no animation event “{text}”"));
        };
        let (_, period, number) = EVENTS[found];
        self.text(at, text);
        self.set(at + 0x28, u32::from(period));
        self.set(at + 0x2c, number);
        for (key, place, wanted) in [("Moments", 8, false), ("Periods", 0x18, true)] {
            let items = list(doc.get(key))?;
            if wanted != period && !items.is_empty() {
                let right = if period { "Periods" } else { "Moments" };
                return name.error(format!("“{text}” needs {right}, not {key}"));
            }
            let first = self.array(at + place, items.len(), 0x18);
            for (i, item) in items.iter().enumerate() {
                let at = first + i * 0x18;
                let times: &[&str] = if wanted { &["from", "to"] } else { &["Frame"] };
                only(item, &[times, &["Values"]].concat())?;
                for (k, time) in times.iter().enumerate() {
                    let time = parse_f32(need(item, time)?)?;
                    self.set(at + 16 + k * 4, time.to_bits());
                }
                self.values(at, list(item.get("Values"))?)?;
            }
        }
        Ok(())
    }

    fn values(&mut self, at: usize, values: &[Doc]) -> Result<()> {
        let places = self.array(at, values.len(), 8);
        for (i, value) in values.iter().enumerate() {
            let at = self.data.len();
            self.set_pointer(places + i * 8, at);
            self.data.resize(at + 16, 0);
            match &value.kind {
                Kind::Scalar { text, quoted: true } => {
                    self.set(at, 5);
                    self.text(at + 8, text);
                }
                Kind::Scalar { text, .. } => {
                    if let Ok(number) = parse_int::<i32>(value) {
                        self.set(at + 8, number as u32);
                    } else if let Ok(number) = parse_f32(value) {
                        self.set(at, 1);
                        self.set(at + 8, number.to_bits());
                    } else {
                        self.set(at, 5);
                        self.text(at + 8, text);
                    }
                }
                Kind::List(parts) if parts.len() == 3 => {
                    self.data.resize(at + 24, 0);
                    self.set(at, 3);
                    for (k, part) in parts.iter().enumerate() {
                        self.set(at + 8 + k * 4, parse_f32(part)?.to_bits());
                    }
                }
                _ => return value.error("A number, a text or a list of three numbers is expected"),
            }
        }
        Ok(())
    }

    fn done(mut self) -> Result<Vec<u8>> {
        let start = self.data.len();
        for (at, place) in std::mem::take(&mut self.texts) {
            self.set_pointer(at, start + place);
        }
        let Ok(total) = u32::try_from(start + self.pool.len()) else {
            return invalid("The file would be too large");
        };
        self.set(8, total);
        self.set(0xd4, start as u32);
        self.set(0xd8, self.pool.len() as u32);
        self.data.append(&mut self.pool);
        Ok(self.data)
    }
}

/// Name, braucht einen Zeitraum, Nummer. Nach Namen sortiert, sonst findet die Suche nichts.
const EVENTS: [(&str, bool, u32); 139] = [
    ("AcceptInput", true, 4),
    ("AcceptOneTouchBond", true, 55),
    ("ActivateArmorAbility", false, 44),
    ("ActivateWeaponAbility", false, 39),
    ("AnmGroup", true, 27),
    ("AnmSeqCancel", true, 6),
    ("ApproachStart", false, 36),
    ("AtCollision", true, 0),
    ("AtSound", false, 0),
    ("AttachmentVisibleOn", true, 83),
    ("AttackCharge", false, 1),
    ("AwarenessScale", true, 16),
    ("BounceSuppressor", true, 96),
    ("BowCharge", true, 67),
    ("Break", false, 8),
    ("BurstPeriod", true, 58),
    ("ChanceAttackAfter", true, 35),
    ("ChangableSprain", false, 45),
    ("ChangeForm", true, 52),
    ("ChangeGlideAnm", true, 80),
    ("ChangeSeFloorContact", true, 47),
    ("ChangeSignal", false, 27),
    ("ClimbEnd", false, 41),
    ("CrossFade", false, 12),
    ("DecideAttackPos", false, 42),
    ("DisableAIScheduleLOD", true, 90),
    ("DisableArmFaceEvent", true, 98),
    ("DisableBoneModifier", true, 85),
    ("DisableGuard", true, 92),
    ("DisableHandIK", true, 81),
    ("DisableIKTargetRotation", true, 99),
    ("DisableSpineIK", true, 97),
    ("Dodge", true, 62),
    ("DungeonBossGoronBreakableRoot", true, 72),
    ("DungeonBossZoraFinVisible", true, 59),
    ("DungeonBossZoraSharkFinVisible", true, 60),
    ("DungeonGoronBossRestoreLLeg", false, 47),
    ("DungeonGoronBossRestoreRLeg", false, 46),
    ("EffectOn", true, 44),
    ("EmitEffect", false, 14),
    ("EyeBlink", false, 13),
    ("EyelidControl", true, 23),
    ("Face", false, 9),
    ("FaceTalk", false, 10),
    ("FadeStart", false, 33),
    ("FailedCancel", true, 9),
    ("FireExtinguish", false, 17),
    ("FittingModelToSlope", true, 88),
    ("FixPlayerLookPos", true, 77),
    ("FixedMoveDirection", true, 28),
    ("Flap", false, 28),
    ("FloorContact", true, 54),
    ("FootIK", true, 95),
    ("ForbidJustAvoid", true, 86),
    ("ForbidRagdoll", true, 78),
    ("FreeMoving", true, 39),
    ("GetOffBack", true, 63),
    ("GrabDelete", false, 18),
    ("Guard", true, 5),
    ("GuardBreak", true, 94),
    ("HasToSyncRiderAnm", true, 89),
    ("IK", true, 26),
    ("InvalidAutoHeadLookIK", true, 66),
    ("InvalidChangeGlideAnm", true, 82),
    ("JstAvdRec", true, 3),
    ("Jump", false, 7),
    ("JumpCancel", true, 8),
    ("JustGuard", true, 56),
    ("KeepBoneControlAngle", true, 38),
    ("LadderStepSync", true, 87),
    ("Lie", true, 40),
    ("LimitLookIK", true, 61),
    ("LookIKReturn", true, 93),
    ("ModelInvisible", true, 24),
    ("MogurudoVacuum", true, 74),
    ("MogurudoWaitEating", true, 71),
    ("NoAutoAim", true, 37),
    ("NoBlinkChangeFaceEmotion", true, 91),
    ("NoChangeAS", true, 12),
    ("NoChangeFaceAS", true, 13),
    ("NoCurveInputAS", true, 14),
    ("NoFaceControll", true, 22),
    ("NoFeedbackControl", true, 34),
    ("NoSeFloorContact", true, 41),
    ("NoSpurs", true, 57),
    ("NoWeaponAbility", true, 65),
    ("Noise", true, 15),
    ("NpcRitoLanding", false, 38),
    ("NpcRitoTakeOff", false, 37),
    ("ObjGrab", false, 3),
    ("ObjPut", false, 4),
    ("ObjThrow", false, 2),
    ("OffCloth", true, 33),
    ("OffHelperBone", true, 30),
    ("OffTgSensorFilter", true, 29),
    ("OverrideReaction", true, 64),
    ("ParameterChange", false, 20),
    ("PlayerFace", false, 34),
    ("PreAttack", true, 48),
    ("PredictionShoot", true, 25),
    ("Ragdoll", true, 2),
    ("ReleaseReinsL", true, 20),
    ("ReleaseReinsR", true, 21),
    ("ReleaseStirrupL", true, 18),
    ("ReleaseStirrupR", true, 19),
    ("ReleaseWeapon", true, 49),
    ("RemovePartial", true, 53),
    ("RequestZonauMaterial", false, 43),
    ("ResetBoneControl", false, 25),
    ("Rolling", true, 68),
    ("Rotate", true, 11),
    ("RumbleControllerHold", true, 50),
    ("RumbleControllerTrigger", false, 31),
    ("ShapeChange", true, 36),
    ("SheikahStoneGrabWaist", false, 23),
    ("SheikahStoneGrabWaistRight", false, 40),
    ("SheikahStoneReturnWaist", false, 24),
    ("Show", false, 30),
    ("Showing", true, 76),
    ("Slip", true, 42),
    ("SpecialBoneControl", true, 31),
    ("Spraining", true, 84),
    ("SpurKick", false, 35),
    ("StartFeedbackControl", false, 19),
    ("SwordCancel", true, 7),
    ("SwordCancelStart", false, 48),
    ("Sync", true, 32),
    ("Trans", true, 10),
    ("UpdateAtCol", false, 11),
    ("UpdateHeartGauge", false, 29),
    ("Voice", false, 16),
    ("WeaponBlur", true, 17),
    ("WeaponBreakFinish", true, 45),
    ("WeaponDrawn", false, 5),
    ("WeaponHold", false, 6),
    ("WeaponInvisible", true, 69),
    ("YunboAccessoryVisible", true, 70),
    ("ZonauGolemEnableZonauParts", true, 75),
    ("ZonauGolemEyeLightOn", true, 73),
];
