//! Etwas Neues bauen: Kopie anlegen, Werte setzen, eigenes Aussehen, auf die Karte stellen.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use formats::{
    byml::{Byml, Node},
    mcpk,
    msbt::Msbt,
    sarc::Sarc,
    tags::actor_path,
};
use model::{
    animation,
    figure::Figure,
    material::{self, Kind as Part, Names, Value},
};

use crate::{
    GamePath, Workspace,
    actor::{NewActor, pack, reference},
    connect, index,
    map::{Map, Vec3, section},
    shell::{self, Shell, figure_of},
    terrain::Terrain,
};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Weapon,
    Bow,
    Shield,
    Armor,
    Chest,
    Enemy,
    Item,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 8] = [
        Kind::Weapon,
        Kind::Bow,
        Kind::Shield,
        Kind::Armor,
        Kind::Chest,
        Kind::Enemy,
        Kind::Item,
        Kind::Other,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Weapon => "Weapon",
            Kind::Bow => "Bow",
            Kind::Shield => "Shield",
            Kind::Armor => "Armor",
            Kind::Chest => "Chest",
            Kind::Enemy => "Enemy",
            Kind::Item => "Item",
            Kind::Other => "Anything else",
        }
    }

    pub fn example(self) -> &'static str {
        match self {
            Kind::Weapon => "Weapon_Sword_070",
            Kind::Bow => "Weapon_Bow_001",
            Kind::Shield => "Weapon_Shield_001",
            Kind::Armor => "Armor_001_Head",
            Kind::Chest => "TBox_Field_Iron",
            Kind::Enemy => "Enemy_Bokoblin_Junior",
            Kind::Item => "Item_Fruit_A",
            Kind::Other => "FldObj_…, Npc_…, Animal_…",
        }
    }

    pub fn of(actor: &str) -> Self {
        let starts = |list: &[&str]| list.iter().any(|s| actor.starts_with(s));
        if starts(&["Weapon_Sword_", "Weapon_Lsword_", "Weapon_Spear_"]) {
            Kind::Weapon
        } else if starts(&["Weapon_Bow_"]) {
            Kind::Bow
        } else if starts(&["Weapon_Shield_"]) {
            Kind::Shield
        } else if starts(&["Armor_"]) {
            Kind::Armor
        } else if starts(&["TBox_"]) {
            Kind::Chest
        } else if starts(&["Enemy_"]) {
            Kind::Enemy
        } else if starts(&["Item_"]) {
            Kind::Item
        } else {
            Kind::Other
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Power,
    Life,
    Heal,
    Buying,
    Selling,
}

impl Field {
    pub const ALL: [Field; 5] = [
        Field::Power,
        Field::Life,
        Field::Heal,
        Field::Buying,
        Field::Selling,
    ];

    pub fn name(self, kind: Kind) -> &'static str {
        match (self, kind) {
            (Field::Power, Kind::Armor) => "Defense",
            (Field::Power, Kind::Shield) => "Guard",
            (Field::Power, _) => "Attack",
            (Field::Life, Kind::Weapon | Kind::Bow | Kind::Shield) => "Durability",
            (Field::Life, _) => "Life",
            (Field::Heal, _) => "Heals",
            (Field::Buying, _) => "Buying price",
            (Field::Selling, _) => "Selling price",
        }
    }

    /// Dasselbe steht nochmal in einer Tabelle, beide müssen zusammenpassen
    fn table(self) -> (&'static str, &'static str) {
        match self {
            Field::Power => ("PouchActorInfo", "EquipmentPerformance"),
            Field::Life => ("GameActorInfo", "MaxLife"),
            Field::Heal => ("PouchActorInfo", "HitPointRecover"),
            Field::Buying => ("PouchActorInfo", "BuyingPrice"),
            Field::Selling => ("PouchActorInfo", "SellingPrice"),
        }
    }
}

/// Was eine Waffe besonders gut kann
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Boomerang,
    Wind,
    Sneak,
    Flurry,
    Charge,
    Wet,
    Fused,
    LastHeart,
    AlmostBroken,
}

impl Effect {
    pub const ALL: [Effect; 10] = [
        Effect::None,
        Effect::Boomerang,
        Effect::Wind,
        Effect::Sneak,
        Effect::Flurry,
        Effect::Charge,
        Effect::Wet,
        Effect::Fused,
        Effect::LastHeart,
        Effect::AlmostBroken,
    ];

    pub fn text(self) -> &'static str {
        match self {
            Effect::None => "None",
            Effect::Boomerang => "Comes back when thrown",
            Effect::Wind => "Makes wind",
            Effect::Sneak => "Stronger sneakstrikes",
            Effect::Flurry => "Stronger flurry rushes",
            Effect::Charge => "Charges faster",
            Effect::Wet => "Stronger when wet",
            Effect::Fused => "Stronger with something fused to it",
            Effect::LastHeart => "Stronger at one heart",
            Effect::AlmostBroken => "Stronger when almost broken",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Effect::None => "",
            Effect::Boomerang => "Boomerang",
            Effect::Wind => "CreateWind",
            Effect::Sneak => "StealthAttackUp",
            Effect::Flurry => "RushDamageUp",
            Effect::Charge => "ChargeSpeedUp",
            Effect::Wet => "WaterDamageUp",
            Effect::Fused => "AttachmentDamageUp",
            Effect::LastHeart => "HystericalStrength",
            Effect::AlmostBroken => "RicketyDamageUp",
        }
    }

    fn of(key: &str) -> Option<Self> {
        let mut all = Self::ALL.into_iter().skip(1);
        all.find(|e| e.key() == key)
    }
}

/// Regeln, die am Original hängen und bei einer Kopie nur stören
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special {
    MasterSword,
    Upgrade,
}

impl Special {
    pub fn text(self) -> &'static str {
        match self {
            Special::MasterSword => "Remove the special rules of the Master Sword",
            Special::Upgrade => "Remove the upgrade, it would turn into the original",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub kind: Kind,
    pub values: Vec<(Field, i32)>,
    pub special: Vec<Special>,
    /// `None`, wenn es keine Waffe ist
    pub effect: Option<Effect>,
    pub has_model: bool,
    pub horns: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    pub x: f32,
    pub z: f32,
    /// `None` stellt es auf den Boden
    pub height: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct Wish {
    pub actor: NewActor,
    pub values: Vec<(Field, i32)>,
    pub plain: bool,
    /// `None` lässt alles wie bei der Vorlage
    pub effect: Option<Effect>,
    /// Eigene Modelldatei, kopiert von diesem Actor
    pub look: Option<String>,
    /// Eigene Hülle aus einer 3D-Datei, dann zählt `look` nicht
    pub shell: Option<Shell>,
    /// Hörner sind eigene Gegenstände am Kopf und gehören nicht zum Modell
    pub no_horns: bool,
    pub spot: Option<Spot>,
    /// Nur bei Kisten: was drin liegt
    pub content: String,
}

const BRAIN: &str = "BlackboardParamTables";

fn is_horn(table: &Node) -> bool {
    table.text().is_some_and(|t| t.contains("/EnemyHornUser."))
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn set(node: &mut Node, key: &str, value: Node) {
    if let Some(old) = node.get_mut(key) {
        *old = value;
    } else if let Node::Map(items) = node {
        let at = items.partition_point(|(k, _)| k.as_str() < key);
        items.insert(at, (key.to_owned(), value));
    }
}

fn drop_key(node: &mut Node, key: &str) {
    if let Node::Map(items) = node {
        items.retain(|(k, _)| k != key);
    }
}

fn whole(node: &Node) -> Option<i32> {
    match node {
        Node::S32(v) => Some(*v),
        Node::U32(v) => i32::try_from(*v).ok(),
        _ => None,
    }
}

fn row<'a>(table: &'a mut Byml, actor: &str) -> Option<&'a mut Node> {
    let names = [actor.to_owned(), actor_path(actor).concat()];
    let Node::Array(rows) = &mut table.root else {
        return None;
    };
    rows.iter_mut().find(|row| {
        let id = row.get("__RowId").and_then(Node::text);
        id.is_some_and(|id| names.iter().any(|n| n == id))
    })
}

/// Steht in `ActorInfo`, zum Beispiel `Enemy`
pub(crate) fn category(workspace: &Workspace, actor: &str) -> Option<String> {
    let mut table = workspace
        .read_byml(&workspace.table("ActorInfo").ok()?)
        .ok()?;
    let category = row(&mut table, actor)?.get("Category")?;
    category.text().map(str::to_owned)
}

fn is_master(name: &str) -> bool {
    name.contains("MasterSword")
}

fn main_file(actor: &str) -> String {
    format!("Actor/{actor}.engine__actor__ActorParam")
}

/// Ein Actor-Archiv, Dateien heißen hier ohne `.bgyml`
struct Pack {
    actor: String,
    sarc: Sarc,
}

impl Pack {
    fn open(workspace: &Workspace, actor: &str) -> Result<Self> {
        let data = workspace
            .read(&pack(actor))
            .map_err(|_| format!("{actor} does not exist."))?;
        Ok(Self {
            actor: actor.to_owned(),
            sarc: Sarc::parse(&data).map_err(text)?,
        })
    }

    fn get(&self, file: &str) -> Option<Byml> {
        Byml::parse(&self.sarc.get(&format!("{file}.bgyml"))?.data).ok()
    }

    fn put(&mut self, file: &str, byml: &Byml) -> Result<()> {
        self.sarc
            .set(&format!("{file}.bgyml"), byml.write().map_err(text)?);
        Ok(())
    }

    fn main(&self) -> Result<Byml> {
        self.get(&main_file(&self.actor))
            .ok_or_else(|| format!("The archive of {} is unusual.", self.actor))
    }

    fn part(&self, name: &str) -> Option<String> {
        let main = self.main().ok()?;
        let target = main.root.get("Components")?.get(name)?.text()?;
        reference(target).map(str::to_owned)
    }

    /// Wie `part`, sieht aber auch bei den Vorlagen nach, von denen der Actor erbt
    fn inherited(&self, name: &str) -> Option<String> {
        let mut file = main_file(&self.actor);
        for _ in 0..10 {
            let byml = self.get(&file)?;
            if let Some(target) = byml.root.get("Components").and_then(|c| c.get(name)) {
                return reference(target.text()?).map(str::to_owned);
            }
            file = reference(byml.root.get("$parent")?.text()?)?.to_owned();
        }
        None
    }

    /// Was nicht in der Datei steht, kommt von `$parent`.
    fn find(&self, file: &str, key: &str) -> Option<Node> {
        let mut file = file.to_owned();
        for _ in 0..10 {
            let byml = self.get(&file)?;
            if let Some(value) = byml.root.get(key) {
                return Some(value.clone());
            }
            file = reference(byml.root.get("$parent")?.text()?)?.to_owned();
        }
        None
    }

    /// Womit der Actor alles denkt, und ob ein Horn dabei ist
    fn horns(&self) -> Option<Node> {
        let list = self.find(&self.inherited("BlackboardRef")?, BRAIN)?;
        let Node::Array(items) = &list else {
            return None;
        };
        items.iter().any(is_horn).then_some(list)
    }

    fn place(&self, field: Field) -> Option<(String, &'static str)> {
        let table = |name: &str| {
            let table = self.get(&self.part("GameParameterTableRef")?)?;
            let target = table.root.get("Components")?.get(name)?.text()?;
            reference(target).map(str::to_owned)
        };
        let (file, key) = match field {
            Field::Power => [
                ("WeaponRef", "BaseAttack"),
                ("BowRef", "BaseAttack"),
                ("ShieldRef", "GuardPower"),
                ("ArmorRef", "BaseDefense"),
            ]
            .into_iter()
            .find_map(|(part, key)| Some((self.part(part)?, key)))?,
            Field::Life => {
                let life = self.find(&self.part("LifeRef")?, "LifeParameters")?;
                (reference(life.text()?)?.to_owned(), "MaxLife")
            }
            Field::Heal => (table("CureParam")?, "HitPointRecover"),
            Field::Buying => (table("PriceParam")?, "BuyingPrice"),
            Field::Selling => (table("PriceParam")?, "SellingPrice"),
        };
        self.get(&file).map(|_| (file, key))
    }

    /// Macht aus einer geteilten Datei eine eigene und gibt ihren Namen zurück.
    fn own(&mut self, part: &str) -> Result<Option<String>> {
        let Some(file) = self.inherited(part) else {
            return Ok(None);
        };
        let Some(byml) = self.get(&file) else {
            return Ok(None);
        };
        let (folder, base) = file.rsplit_once('/').unwrap_or(("", &file));
        let rest = base.strip_prefix(self.actor.as_str());
        if rest.is_some_and(|r| r.starts_with(['.', '_'])) {
            return Ok(Some(file));
        }
        let ending = base.split_once('.').map_or("", |(_, e)| e);
        let own = format!("{folder}/{}.{ending}", self.actor);
        self.put(&own, &byml)?;
        self.parts(|parts| set(parts, part, Node::String(format!("?{own}.bgyml"))))?;
        Ok(Some(own))
    }

    fn parts(&mut self, change: impl FnOnce(&mut Node)) -> Result<()> {
        let mut main = self.main()?;
        if let Some(parts) = main.root.get_mut("Components") {
            change(parts);
        }
        self.put(&main_file(&self.actor.clone()), &main)
    }

    fn change(&mut self, file: &str, change: impl FnOnce(&mut Node)) -> Result<()> {
        let mut byml = self
            .get(file)
            .ok_or_else(|| format!("{file} is missing."))?;
        change(&mut byml.root);
        self.put(file, &byml)
    }

    /// Yiga geben sofort auf und verschwinden, wenn sie beim Laden niemanden sehen
    fn gives_up(&self) -> bool {
        let action = "Game/BSA/ActionSeqContainer/PopChaseEnemyBase_GiveUp.";
        self.sarc.files.iter().any(|f| f.name.starts_with(action))
    }

    /// Steht oft nur in der Datei, von der die Waffe erbt
    fn kinds(&self) -> Vec<Node> {
        let part = self.part("WeaponRef");
        match part.and_then(|f| self.find(&f, "SubType")) {
            Some(Node::Array(list)) => list,
            _ => Vec::new(),
        }
    }

    fn effect(&self) -> Effect {
        let kinds = self.kinds();
        let mut known = kinds.iter().filter_map(|k| Effect::of(k.text()?));
        known.next().unwrap_or(Effect::None)
    }

    fn special(&self) -> Vec<Special> {
        let mut out = Vec::new();
        let deal = self
            .part("PouchContentRef")
            .and_then(|f| self.find(&f, "SpecialDeal"));
        if deal.as_ref().and_then(Node::text).is_some_and(is_master) {
            out.push(Special::MasterSword);
        }
        let armor = self.part("ArmorRef");
        let next = armor.and_then(|f| self.find(&f, "NextRankActor"));
        if next
            .as_ref()
            .and_then(Node::text)
            .is_some_and(|n| !n.is_empty())
        {
            out.push(Special::Upgrade);
        }
        out
    }
}

/// Tabellen werden nur einmal gelesen und am Ende geschrieben.
struct Tables<'a> {
    workspace: &'a Workspace,
    open: BTreeMap<&'static str, (GamePath, Byml)>,
}

impl Tables<'_> {
    fn row(&mut self, table: &'static str, actor: &str) -> Result<Option<&mut Node>> {
        if !self.open.contains_key(table) {
            let path = self.workspace.table(table)?;
            let byml = self.workspace.read_byml(&path)?;
            self.open.insert(table, (path, byml));
        }
        let (_, byml) = self.open.get_mut(table).ok_or("The table is missing")?;
        Ok(row(byml, actor))
    }

    fn save(&self) -> Result<()> {
        for (path, byml) in self.open.values() {
            self.workspace.write_byml(path, byml)?;
        }
        Ok(())
    }
}

/// Namen im Spiel, damit man nicht raten muss, was `Weapon_Sword_070` ist.
pub fn shown_names(workspace: &Workspace) -> BTreeMap<String, String> {
    let files = workspace.list("Mals").unwrap_or_default();
    let english = files.iter().find(|f| f.path.name().starts_with("EUen"));
    let english = english.or_else(|| files.iter().find(|f| f.path.name().starts_with("USen")));
    let Some(data) = english.and_then(|f| workspace.read(&f.path).ok()) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for file in Sarc::parse(&data).map_or_else(|_| Vec::new(), |s| s.files) {
        if !file.name.starts_with("ActorMsg/") {
            continue;
        }
        for message in Msbt::parse(&file.data).map_or_else(|_| Vec::new(), |m| m.messages) {
            if let Some(actor) = message.label.strip_suffix("_Name") {
                let name = without_tags(&message.text);
                if !name.is_empty() {
                    out.entry(actor.to_owned()).or_insert(name);
                }
            }
        }
    }
    out
}

/// Was in eine Truhe passt
#[derive(Default)]
pub struct Goods {
    pub items: Vec<String>,
    /// Was man an Waffen und Schilde kleben kann
    pub parts: Vec<String>,
    pub names: BTreeMap<String, String>,
}

impl Goods {
    pub fn read(workspace: &Workspace) -> Self {
        let rows = |table: &str| {
            let byml = workspace.table(table).and_then(|t| workspace.read_byml(&t));
            match byml.map(|b| b.root) {
                Ok(Node::Array(rows)) => rows,
                _ => Vec::new(),
            }
        };
        let id = |row: &Node| Some(row.get("__RowId")?.text()?.to_owned());
        let mut names = shown_names(workspace);
        let mut items = Vec::new();
        for row in rows("PouchActorInfo") {
            let Some(name) = id(&row) else { continue };
            let other = |key: &str| names.get(short(row.get(key)?.text()?));
            let shown = if names.contains_key(&name) {
                None
            } else if let Some(map) = other("TreasureMapContent") {
                Some(format!("Old Map to {map}"))
            } else if let (Some(one), Some(Node::S32(count))) =
                (other("BundleActor"), row.get("BundleActorNum"))
            {
                Some(format!("{one} x{count}"))
            } else {
                // Item_Cook_C_17_Guts_Lv1 ist auch nur ein Item_Cook_C_17
                let ends = name.rmatch_indices('_');
                ends.filter_map(|(end, _)| names.get(&name[..end]))
                    .next()
                    .cloned()
            };
            if let Some(shown) = shown {
                names.insert(name.clone(), shown);
            }
            items.push(name);
        }
        let parts = rows("AttachmentActorInfo").iter().filter_map(id).collect();
        Self {
            items,
            parts,
            names,
        }
    }
}

/// `Work/Actor/X.engine__actor__ActorParam.gyml` ist einfach X.
fn short(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

/// Rund um Dörfer lässt das Spiel Gegner verschwinden, sobald man näher kommt.
pub fn enemies_vanish(workspace: &Workspace, x: f32, z: f32) -> Result<bool> {
    // so eine zone kann aus dem nachbarfeld herüberragen
    let corners = [
        (-200.0, -200.0),
        (-200.0, 200.0),
        (200.0, -200.0),
        (200.0, 200.0),
    ];
    let parts: BTreeSet<String> = corners
        .iter()
        .filter_map(|(a, b)| section(x + a, z + b))
        .collect();
    for part in parts {
        let file = GamePath(format!("Banc/MainField/{part}_Static.bcett.byml.zs"));
        let byml = workspace.read_byml(&file)?;
        let Some(Node::Array(items)) = byml.root.get("Actors") else {
            continue;
        };
        if items.iter().any(|item| keeps_out(item, x, z) == Some(true)) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn keeps_out(item: &Node, x: f32, z: f32) -> Option<bool> {
    let shape = item.get("Gyaml")?.text()?;
    let shape = shape.strip_prefix("ForbidAutoPlacementArea")?;
    if item.get("Dynamic")?.get("NonEnemySearch") != Some(&Node::Bool(true)) {
        return Some(false);
    }
    let three = |key: &str| match item.get(key) {
        Some(Node::Array(list)) => match list[..] {
            [Node::F32(a), Node::F32(b), Node::F32(c)] => Some([a, b, c].map(f32::from_bits)),
            _ => None,
        },
        _ => None,
    };
    let (at, size) = (three("Translate")?, three("Scale").unwrap_or([1.0; 3]));
    let turn = three("Rotate").unwrap_or_default();
    // auf den kopf gestellt dreht es sich andersrum
    let flipped = turn[0].abs() > std::f32::consts::FRAC_PI_2;
    let (sin, cos) = if flipped { -turn[1] } else { turn[1] }.sin_cos();
    let (dx, dz) = (x - at[0], z - at[2]);
    Some(match shape {
        "Box" => {
            let (a, b) = (cos * dx - sin * dz, sin * dx + cos * dz);
            a.abs() < size[0] / 2.0 && b.abs() < size[2] / 2.0
        }
        "Sphere" | "Cylinder" => dx.hypot(dz) < size[0],
        _ => false,
    })
}

/// Ein Actor, den es nur im Mod gibt
pub struct Own {
    pub actor: String,
    /// So wie die Karte im Spiel zählt: Osten und Norden
    pub places: Vec<[i32; 2]>,
}

pub fn own_actors(workspace: &Workspace) -> Result<Vec<Own>> {
    let Some(overlay) = &workspace.overlay else {
        return Ok(Vec::new());
    };
    let files = index(&overlay.join("Pack/Actor")).map_err(|e| e.to_string())?;
    let mut out: Vec<Own> = files
        .iter()
        .filter_map(|f| f.strip_suffix(".pack.zs"))
        .filter(|a| !workspace.dump.join(pack(a).outer()).is_file())
        .map(|a| Own {
            actor: a.to_owned(),
            places: Vec::new(),
        })
        .collect();
    if out.is_empty() {
        return Ok(out);
    }
    let maps = index(&overlay.join("Banc")).map_err(|e| e.to_string())?;
    for map in maps.iter().filter(|m| m.ends_with(".bcett.byml.zs")) {
        // eine kaputte karte soll nicht die ganze liste verstecken
        let Ok(byml) = workspace.read_byml(&GamePath(format!("Banc/{map}"))) else {
            continue;
        };
        let Some(Node::Array(items)) = byml.root.get("Actors") else {
            continue;
        };
        for item in items {
            let name = item.get("Gyaml").and_then(Node::text);
            let Some(own) = out.iter_mut().find(|o| Some(o.actor.as_str()) == name) else {
                continue;
            };
            if let Some(Node::Array(place)) = item.get("Translate")
                && let [Node::F32(x), _, Node::F32(z)] = place[..]
            {
                let [x, z] = [x, z].map(|v| f32::from_bits(v).round() as i32);
                own.places.push([x, -z]);
            }
        }
    }
    Ok(out)
}

fn without_tags(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("{{") {
        out += before;
        rest = after.split_once("}}").map_or("", |(_, r)| r);
    }
    out += rest;
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Workspace {
    /// Was man bei einer Kopie dieses Actors einstellen kann
    pub fn facts(&self, actor: &str) -> Result<Facts> {
        let pack = Pack::open(self, actor)?;
        let values = Field::ALL.into_iter().filter_map(|field| {
            let (file, key) = pack.place(field)?;
            Some((field, whole(&pack.find(&file, key)?)?))
        });
        let model = pack.part("ModelInfoRef").and_then(|f| {
            let get = |key| pack.find(&f, key)?.text().map(str::to_owned);
            Some(model_file(&get("ModelProjectName")?, &get("FmdbName")?))
        });
        Ok(Facts {
            kind: Kind::of(actor),
            values: values.collect(),
            special: pack.special(),
            effect: (Kind::of(actor) == Kind::Weapon).then(|| pack.effect()),
            has_model: model.is_some_and(|m| self.exists(&m)),
            horns: pack.horns().is_some(),
        })
    }

    /// Baut alles zusammen. Geht was schief, sieht der Mod danach aus wie vorher.
    pub fn create(&self, wish: &Wish) -> Result<Vec<String>> {
        let overlay = self.overlay.as_ref().ok_or("Open a mod first.")?;
        let mut before = BTreeMap::new();
        for name in index(overlay).map_err(text)? {
            let shared = ["RSDB/", "GameData/", "Mals/", "Banc/"];
            let data = shared
                .iter()
                .any(|s| name.starts_with(s))
                .then(|| fs::read(overlay.join(&name)));
            before.insert(name, data.transpose().map_err(text)?);
        }
        let done = self.create_all(wish);
        if done.is_err() {
            for name in index(overlay).map_err(text)? {
                match before.get(&name) {
                    Some(Some(data)) => self.put_back(&name, Some(data))?,
                    Some(None) => {}
                    None => self.put_back(&name, None)?,
                }
            }
        }
        done
    }

    fn create_all(&self, wish: &Wish) -> Result<Vec<String>> {
        let name = wish.actor.name.as_str();
        let kind = Kind::of(&wish.actor.from);
        if !wish.content.is_empty() {
            if kind != Kind::Chest || wish.spot.is_none() {
                return Err("Only a chest with a place on the map can hold something.".into());
            }
            if !self.exists(&pack(&wish.content)) {
                return Err(format!("{} does not exist.", wish.content));
            }
        }
        let mut report = self.create_actor(&wish.actor)?;
        let mut own = Pack::open(self, name)?;
        let mut tables = Tables {
            workspace: self,
            open: BTreeMap::new(),
        };
        for &(field, value) in &wish.values {
            set_value(&mut own, &mut tables, field, value)?;
            report.push(format!("{}: {value}", field.name(kind)));
        }
        if wish.plain {
            for special in own.special() {
                match special {
                    Special::MasterSword => no_master_sword(&mut own, &mut tables)?,
                    Special::Upgrade => no_upgrade(&mut own, &mut tables)?,
                }
                report.push(special.text().replacen("Remove", "Removed", 1));
            }
        }
        if let Some(effect) = wish.effect.filter(|e| *e != own.effect()) {
            set_effect(&mut own, &mut tables, effect)?;
            report.push(format!("Special effect: {}", effect.text()));
        }
        let from = wish.actor.from.as_str();
        let look = wish.look.as_deref().filter(|l| !l.is_empty());
        if let Some(shell) = &wish.shell {
            let figure = figure_of(&shell.file)?;
            let hull = Some((&*figure, shell));
            self.own_look(&mut own, &mut tables, from, from, hull, &mut report)?;
            report.push(format!("Looks like {}", shell.file.display()));
        } else if let Some(look) = look {
            match self.other_bones(from, look)? {
                Some(figure) => {
                    let shell = Shell::default();
                    let hull = Some((&figure, &shell));
                    self.own_look(&mut own, &mut tables, from, from, hull, &mut report)?;
                    report.push(format!(
                        "{look} has other bones than {from}, so its look was fitted onto {from}"
                    ));
                }
                None => self.own_look(&mut own, &mut tables, look, from, None, &mut report)?,
            }
        }
        if let Some(Node::Array(mut list)) = own.horns().filter(|_| wish.no_horns) {
            list.retain(|n| !is_horn(n));
            let file = own.own("BlackboardRef")?;
            let file = file.ok_or("The horns cannot be removed.")?;
            own.change(&file, |root| {
                drop_key(root, "$parent");
                set(root, BRAIN, Node::Array(list));
            })?;
            report.push("Removed the horns".into());
        }
        self.write(&pack(name), own.sarc.write().map_err(text)?)?;
        tables.save()?;
        if let Some(spot) = &wish.spot {
            let tall = tables
                .row("ActorInfo", name)?
                .and_then(|r| r.get("ModelAabbMax")?.get("Z").cloned());
            let tall = match tall {
                Some(Node::F32(bits)) => f32::from_bits(bits),
                _ => 1.0,
            };
            report.push(self.put_on_map(name, kind, spot, tall, &wish.content)?);
            if kind == Kind::Enemy && enemies_vanish(self, spot.x, spot.z)? {
                report.push(
                    "Careful: enemies vanish here, it is too close to a village. Move it.".into(),
                );
            }
            if own.gives_up() {
                report.push(format!(
                    "Careful: {from} vanishes right away if it sees nobody when it appears. \
                     Use another template, like Enemy_Bokoblin_Junior."
                ));
            }
        }
        Ok(report)
    }

    pub(crate) fn model_of(&self, actor: &str) -> Result<GamePath> {
        let missing = || format!("{actor} has no model of its own.");
        let mut tables = Tables {
            workspace: self,
            open: BTreeMap::new(),
        };
        let row = tables.row("ActorInfo", actor)?.ok_or_else(missing)?;
        let get = |key: &str| row.get(key).and_then(Node::text).ok_or_else(missing);
        Ok(model_file(get("ModelProjectName")?, get("FmdbName")?))
    }

    fn own_look(
        &self,
        own: &mut Pack,
        tables: &mut Tables<'_>,
        look: &str,
        from: &str,
        hull: Option<(&Figure, &Shell)>,
        report: &mut Vec<String>,
    ) -> Result<()> {
        let name = own.actor.clone();
        let missing = || format!("{look} has no model of its own.");
        let source = tables
            .row("ActorInfo", look)?
            .cloned()
            .ok_or_else(missing)?;
        let get = |key: &str| source.get(key).and_then(Node::text).ok_or_else(missing);
        let (project, model) = (get("ModelProjectName")?, get("FmdbName")?);
        let old = model_file(project, model);
        if !self.exists(&old) {
            return Err(missing());
        }
        let target = tables
            .row("ActorInfo", &name)?
            .ok_or("The entry in ActorInfo is missing.")?;
        let group = |n: &Node| n.get("Category").and_then(Node::text).map(str::to_owned);
        if group(target) != group(&source) {
            return Err(format!(
                "{from} cannot look like {look}, they are too different."
            ));
        }
        set(target, "ModelProjectName", Node::String(name.clone()));
        if look != from {
            for key in [
                "FmdbName",
                "ModelAabbMax",
                "ModelAabbMin",
                "ModelVariationFmabFrame",
                "ModelVariationFmabName",
            ] {
                match source.get(key) {
                    Some(value) => set(target, key, value.clone()),
                    None => drop_key(target, key),
                }
            }
            // ein größeres modell braucht mehr speicher, sonst lädt das spiel den actor vielleicht nicht
            for key in ["InstanceHeapSize", "PreActorRenderInfoHeapSize"] {
                if let Some(value) = source.get(key)
                    && whole(value) > target.get(key).and_then(whole)
                {
                    set(target, key, value.clone());
                }
            }
        }
        if hull.is_some() {
            // die farbvarianten würden wieder die alte textur draufmachen
            drop_key(target, "ModelVariationFmabFrame");
            drop_key(target, "ModelVariationFmabName");
        }
        let info = own
            .own("ModelInfoRef")?
            .ok_or_else(|| format!("{from} has no model settings of its own."))?;
        let other = Pack::open(self, look)?;
        let variation = other
            .part("ModelInfoRef")
            .and_then(|f| other.find(&f, "ModelVariationAnims"));
        own.change(&info, |root| {
            set(root, "ModelProjectName", Node::String(name.clone()));
            set(root, "FmdbName", Node::String(model.to_owned()));
            if hull.is_some() {
                drop_key(root, "ModelVariationAnims");
            } else if look != from {
                match variation {
                    Some(value) => set(root, "ModelVariationAnims", value),
                    None => drop_key(root, "ModelVariationAnims"),
                }
            }
        })?;
        if look != from && own.part("WeaponRef").is_some() {
            other_sheath(own, tables, &other)?;
        }

        let new = model_file(&name, model);
        let data = self.read(&old)?;
        if let Some((figure, shell)) = hull {
            let (data, dressed) = self.dress(&name, &data, figure, shell, report)?;
            self.write(&new, data)?;
            if shell.has_moves() {
                self.own_moves(own, from, shell, &dressed, report)?;
            }
            let moving = |project: &str| GamePath(format!("Model/{project}.anim.bfres.zs"));
            if self.exists(&moving(project)) {
                self.write(&moving(&name), self.read(&moving(project))?)?;
            }
            report.push(format!("{new}: own model"));
            return Ok(());
        }
        let mut body = mcpk::Package::parse(&data).map_err(text)?.body;
        let names = self.read(&GamePath(material::NAMES.into()))?;
        let names = Names::read(&names).map_err(text)?;
        let moving = GamePath(format!("Model/{project}.anim.bfres.zs"));
        let moving = self.exists(&moving).then_some(moving);
        let mut copied = BTreeMap::new();
        let mut renamed = BTreeMap::new();
        for sheet in material::read(&body, &names)
            .map_err(text)?
            .iter()
            .flatten()
        {
            for entry in sheet.entries.iter().filter(|e| e.kind == Part::Texture) {
                let Value::Text(texture) = &entry.value else {
                    continue;
                };
                let Some(rest) = own_texture(texture, [look, model, project]) else {
                    continue;
                };
                let to = format!("{name}_{rest}");
                let file = |n: &str| GamePath(format!("TexToGo/{n}.txtg"));
                if !copied.contains_key(texture) {
                    if !self.exists(&file(texture)) {
                        continue;
                    }
                    self.write(&file(&to), self.read(&file(texture))?)?;
                    copied.insert(texture.clone(), file(&to));
                    renamed.insert(texture.clone(), to.clone());
                }
                material::set(&mut body, entry, &Value::Text(to)).map_err(text)?;
            }
        }
        self.write(&new, mcpk::with_body(&data, &body).map_err(text)?)?;
        if let Some(path) = moving {
            let to = GamePath(format!("Model/{name}.anim.bfres.zs"));
            let data = self.read(&path)?;
            // farbvarianten und gefärbte rüstung wechseln hier die textur
            let stem = |n: &str| n.rsplit_once('.').map(|(stem, _)| stem.to_owned());
            let used: BTreeSet<String> = renamed.keys().filter_map(|n| stem(n)).collect();
            for (_, texture) in animation::names(&data) {
                // von jeder farbe gibt es kopf, brust und beine, hier reicht das eigene teil
                if stem(&texture).is_some_and(|s| !used.contains(&s)) {
                    continue;
                }
                let own = [look, model, project].map(|o| own_texture(&texture, [o; 3]));
                let own = own.into_iter().flatten().min_by_key(String::len);
                let Some(rest) = own.filter(|r| *r != texture) else {
                    continue;
                };
                let file = |n: &str| GamePath(format!("TexToGo/{n}.txtg"));
                if renamed.contains_key(&texture) || !self.exists(&file(&texture)) {
                    continue;
                }
                let own = format!("{name}_{rest}");
                self.write(&file(&own), self.read(&file(&texture))?)?;
                copied.insert(texture.clone(), file(&own));
                renamed.insert(texture, own);
            }
            self.write(&to, animation::rename(&data, &renamed).map_err(text)?)?;
        }
        report.push(format!("{new}: own model"));
        report.extend(copied.values().map(|f| format!("{f}: own texture")));
        Ok(())
    }

    /// Eigene Bewegungen brauchen eine eigene Datei, sonst laufen auch alle anderen so.
    fn own_moves(
        &self,
        own: &mut Pack,
        from: &str,
        shell: &Shell,
        model: &model::Model,
        report: &mut Vec<String>,
    ) -> Result<()> {
        let missing = || format!("{from} has no movements which can be replaced.");
        let (old, path) = self.motion_file(from).ok_or_else(missing)?;
        let info = own.own("AnimationRef")?.ok_or_else(missing)?;
        let new = format!("{}_Animation", own.actor);
        let mut list = own.find(&info, "AnimationResources").ok_or_else(missing)?;
        let Node::Array(items) = &mut list else {
            return Err(missing());
        };
        let is_old =
            |n: &&mut Node| n.get("ModelProjectName").and_then(Node::text) == Some(old.as_str());
        let item = items.iter_mut().find(is_old).ok_or_else(missing)?;
        set(item, "ModelProjectName", Node::String(new.clone()));
        own.change(&info, |root| set(root, "AnimationResources", list))?;
        let data = self.with_moves(&self.read(&path)?, shell, model)?;
        let target = GamePath(format!("Model/{new}.anim.bfres.zs"));
        self.write(&target, data)?;
        let skeleton = |name: &str| GamePath(format!("Model/{name}.Skeleton.bfres.mc"));
        if self.exists(&skeleton(&old)) {
            let mut data = self.read(&skeleton(&old))?;
            let bones = shell::open(&data)?;
            if let Some(bones) = bones.with_own_bones_of(model).map_err(text)? {
                data = mcpk::with_body(&data, bones.body()).map_err(text)?;
            }
            self.write(&skeleton(&new), data)?;
        }
        report.push(format!("{target}: own movements"));
        Ok(())
    }

    pub(crate) fn motion_projects(&self, actor: &str) -> Vec<String> {
        let list = || {
            let pack = Pack::open(self, actor).ok()?;
            pack.find(&pack.inherited("AnimationRef")?, "AnimationResources")
        };
        let Some(Node::Array(items)) = list() else {
            return Vec::new();
        };
        let name = |n: &Node| n.get("ModelProjectName")?.text().map(str::to_owned);
        items.iter().filter_map(name).collect()
    }

    fn put_on_map(
        &self,
        name: &str,
        kind: Kind,
        spot: &Spot,
        tall: f32,
        content: &str,
    ) -> Result<String> {
        let part = section(spot.x, spot.z).ok_or("This place is not on the map.")?;
        let file = GamePath(format!("Banc/MainField/{part}_Dynamic.bcett.byml.zs"));
        let height = match spot.height {
            Some(height) => height,
            None => {
                let ground = Terrain::open(self, "MainField")?.look(spot.x, spot.z)?;
                // klingen stecken mit der spitze im boden
                let up = if kind == Kind::Weapon {
                    tall - 0.3
                } else {
                    0.0
                };
                ground.height + up.max(0.0)
            }
        };
        let at: Vec3 = [spot.x, height, spot.z];
        let mut map = Map::default();
        map.open(self, std::slice::from_ref(&file))?;
        let id = map.add(0, name, at).ok_or("The map cannot be changed.")?;
        let extra = match kind {
            Kind::Weapon => {
                let down = [std::f32::consts::FRAC_PI_2, 0.0, 0.0];
                map.place(id, at, down, [1.0; 3]);
                "{IsLevelSensorTarget: false, PlacementMotion_MotionType: 2}".to_owned()
            }
            _ if !content.is_empty() => format!("{{Drop__DropActor: {content}}}"),
            _ => String::new(),
        };
        if !extra.is_empty() {
            let old = map.text(id).ok_or("The map cannot be changed.")?;
            map.set_text(id, &format!("Dynamic: {extra}\n{old}"))?;
        }
        map.save(self)?;
        if kind == Kind::Chest {
            connect::remember_as(self, &[(id.hash, connect::CHEST)])?;
        }
        Ok(format!("{file}: on the map"))
    }
}

fn model_file(project: &str, model: &str) -> GamePath {
    GamePath(format!("Model/{project}.{model}.bfres.mc"))
}

/// Was hinter dem neuen Namen steht. Die Haut von Link bleibt, wie sie ist.
fn own_texture(texture: &str, owners: [&str; 3]) -> Option<String> {
    if texture.starts_with("Link_") {
        return None;
    }
    if let Some(rest) = texture.strip_prefix("CmnTex_") {
        let hash = rest.len() == 32 && rest.bytes().all(|b| b.is_ascii_hexdigit());
        return Some(if hash {
            format!("Cmn_{}", &rest[..8])
        } else {
            rest.into()
        });
    }
    let short = owners.map(|o| o.trim_start_matches("Obj_").trim_start_matches("Enemy_"));
    let rests = owners.into_iter().chain(short);
    let rests = rests.filter_map(|o| texture.strip_prefix(o)?.strip_prefix('_'));
    let rest = rests.min_by_key(|rest| rest.len()).unwrap_or(texture);
    Some(rest.to_owned())
}

fn set_value(own: &mut Pack, tables: &mut Tables<'_>, field: Field, value: i32) -> Result<()> {
    for part in ["BowRef", "ShieldRef"] {
        if field == Field::Power {
            own.own(part)?;
        }
    }
    let (file, key) = own
        .place(field)
        .ok_or("The original does not have this value.")?;
    let base = file.rsplit('/').next().unwrap_or_default();
    if !base.starts_with(own.actor.as_str()) {
        return Err(format!("{file} is shared with other actors."));
    }
    own.change(&file, |root| set(root, key, Node::S32(value)))?;
    let (table, key) = field.table();
    if let Some(row) = tables.row(table, &own.actor)? {
        set(row, key, Node::S32(value));
    }
    Ok(())
}

fn set_effect(own: &mut Pack, tables: &mut Tables<'_>, effect: Effect) -> Result<()> {
    let mut kinds = own.kinds();
    kinds.retain(|k| k.text().and_then(Effect::of).is_none());
    if effect != Effect::None {
        kinds.insert(0, Node::String(effect.key().into()));
    }
    let names: Vec<&str> = kinds.iter().filter_map(Node::text).collect();
    let names = names.join(",");
    let file = own.own("WeaponRef")?;
    let file = file.ok_or("The original does not have special effects.")?;
    own.change(&file, |root| set(root, "SubType", Node::Array(kinds)))?;
    if let Some(row) = tables.row("PouchActorInfo", &own.actor)? {
        if names.is_empty() {
            drop_key(row, "WeaponSubType");
        } else {
            set(row, "WeaponSubType", Node::String(names));
        }
    }
    Ok(())
}

fn other_sheath(own: &mut Pack, tables: &mut Tables<'_>, other: &Pack) -> Result<()> {
    let (Some(to), Some(from)) = (own.part("WeaponRef"), other.part("WeaponRef")) else {
        return Ok(());
    };
    let keys = ["SheathName", "SheathRotateOffset", "SheathTransOffset"];
    let values = keys.map(|k| (k, other.find(&from, k)));
    own.change(&to, |root| {
        for (key, value) in values {
            match value {
                Some(value) => set(root, key, value),
                None => drop_key(root, key),
            }
        }
    })?;
    let sheath = tables
        .row("PouchActorInfo", &other.actor)?
        .and_then(|r| r.get("WeaponSheathName").cloned());
    if let Some(row) = tables.row("PouchActorInfo", &own.actor)? {
        match sheath {
            Some(value) => set(row, "WeaponSheathName", value),
            None => drop_key(row, "WeaponSheathName"),
        }
    }
    Ok(())
}

/// Ohne das hier verschwindet die Kopie nach einem Wurf oder schläft wie das Original.
fn no_master_sword(own: &mut Pack, tables: &mut Tables<'_>) -> Result<()> {
    if let Some(file) = own.own("PouchContentRef")? {
        own.change(&file, |root| drop_key(root, "SpecialDeal"))?;
    }
    own.parts(|parts| {
        for part in [
            "AIInfoRef",
            "ASInfoRef",
            "ASRef",
            "AnimationRef",
            "BlackboardRef",
            "GameParameterTableRef",
            "ShooterRef",
        ] {
            drop_key(parts, part);
        }
    })?;
    let rule = |name: &str| is_master(name) || name == "DefeatMiasma";
    if let Some(file) = own.part("WeaponRef") {
        own.change(&file, |root| {
            let empty = match root.get_mut("SubType") {
                Some(Node::Array(list)) => {
                    list.retain(|n| !n.text().is_some_and(rule));
                    list.is_empty()
                }
                _ => false,
            };
            if empty {
                drop_key(root, "SubType");
            }
        })?;
    }
    if let Some(row) = tables.row("PouchActorInfo", &own.actor)? {
        set(row, "PouchSpecialDeal", Node::String("None".into()));
        let kinds = row.get("WeaponSubType").and_then(Node::text).unwrap_or("");
        let left: Vec<&str> = kinds
            .split(',')
            .filter(|k| !rule(k) && !k.is_empty())
            .collect();
        let left = left.join(",");
        if left.is_empty() {
            drop_key(row, "WeaponSubType");
        } else {
            set(row, "WeaponSubType", Node::String(left));
        }
    }
    Ok(())
}

fn no_upgrade(own: &mut Pack, tables: &mut Tables<'_>) -> Result<()> {
    if let Some(file) = own.part("ArmorRef") {
        own.change(&file, |root| drop_key(root, "NextRankActor"))?;
    }
    if let Some(row) = tables.row("PouchActorInfo", &own.actor)? {
        drop_key(row, "ArmorNextRankActor");
    }
    Ok(())
}
