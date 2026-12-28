//! Redet über den GDB-Zugang direkt mit dem laufenden Spiel, ohne dass ein Mod drin sein muss.
use std::{
    io,
    thread::sleep,
    time::{Duration, Instant},
};

use emulator::gdb::{Gdb, Registers};

#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    Look,
    Teleport([f32; 3]),
    /// So viele Meter über Link, damit nichts im Boden steckt
    Spawn(String, f32),
    Hearts(f32),
    Hour(f32),
    Weather(u32),
    Rupees(i32),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    pub version: &'static str,
    pub position: Option<[f32; 3]>,
    /// Jetzt und höchstens, in ganzen Herzen
    pub hearts: Option<(f32, f32)>,
    pub stamina: Option<f32>,
    pub hour: Option<f32>,
    pub rupees: Option<i32>,
}

struct Table {
    version: &'static str,
    /// Ein Befehl, an dem man die Version erkennt
    sign: (u64, u32),
    frame: u64,
    scene: u64,
    actors: u64,
    spawn: u64,
    set_matrix: u64,
    world: u64,
    set_weather: u64,
    gamedata: u64,
    get_int: u64,
    set_int: u64,
    name: u64,
    components: u64,
    position: u64,
    rotation: u64,
    stamina: u64,
}

// die gleichen zahlen wie in der totk.hpp, der test unten passt drauf auf
const TABLES: [Table; 5] = [
    Table {
        version: "1.0.0",
        sign: (0x021f_74f8, 0xf001_1b68),
        frame: 0x009d_cda4,
        scene: 0x0466_3f08,
        actors: 0x0464_79e0,
        spawn: 0x00a5_fdf8,
        set_matrix: 0x0069_a18c,
        world: 0x045f_4ba8,
        set_weather: 0x01da_88a4,
        gamedata: 0x0464_6c60,
        get_int: 0x0105_7a08,
        set_int: 0x00b9_0968,
        name: 0x210,
        components: 0x220,
        position: 0x2ac,
        rotation: 0x2b8,
        stamina: 0x1358,
    },
    Table {
        version: "1.1.0",
        sign: (0x0227_87f8, 0xf001_1e28),
        frame: 0x00a3_9e64,
        scene: 0x0472_ac58,
        actors: 0x0472_5040,
        spawn: 0x00bd_e0ac,
        set_matrix: 0x0070_e204,
        world: 0x046d_06f8,
        set_weather: 0x01e1_8f38,
        gamedata: 0x0472_42b8,
        get_int: 0x00f4_f588,
        set_int: 0x00b7_ce98,
        name: 0x218,
        components: 0x228,
        position: 0x2b4,
        rotation: 0x2c0,
        stamina: 0x1388,
    },
    Table {
        version: "1.1.1",
        sign: (0x0227_b7e8, 0x9001_1e68),
        frame: 0x0092_b948,
        scene: 0x0473_2b78,
        actors: 0x0472_cf60,
        spawn: 0x00bc_6b08,
        set_matrix: 0x009e_20d0,
        world: 0x046d_8628,
        set_weather: 0x01e1_6008,
        gamedata: 0x0472_c1d8,
        get_int: 0x00f7_918c,
        set_int: 0x00bd_b038,
        name: 0x218,
        components: 0x228,
        position: 0x2b4,
        rotation: 0x2c0,
        stamina: 0x1388,
    },
    Table {
        version: "1.2.0",
        sign: (0x0226_6968, 0xf001_1e28),
        frame: 0x0093_e450,
        scene: 0x0471_94b8,
        actors: 0x0471_38a0,
        spawn: 0x00b6_574c,
        set_matrix: 0x006b_3cd0,
        world: 0x046b_ef00,
        set_weather: 0x01e0_1780,
        gamedata: 0x0471_2b18,
        get_int: 0x00f5_3028,
        set_int: 0x00b2_0318,
        name: 0x218,
        components: 0x228,
        position: 0x2b4,
        rotation: 0x2c0,
        stamina: 0x1388,
    },
    Table {
        version: "1.2.1",
        sign: (0x0227_07c8, 0x9001_1e68),
        frame: 0x009d_1d2c,
        scene: 0x0472_8538,
        actors: 0x0472_2920,
        spawn: 0x00ab_92cc,
        set_matrix: 0x006b_a86c,
        world: 0x046c_df78,
        set_weather: 0x01e0_d604,
        gamedata: 0x0472_1b98,
        get_int: 0x00f3_9b90,
        set_int: 0x00b5_1b08,
        name: 0x218,
        components: 0x228,
        position: 0x2b4,
        rotation: 0x2c0,
        stamina: 0x1388,
    },
];

const RUPEES: u64 = 0xa779_21d7;
const PATIENCE: Duration = Duration::from_secs(5);

struct Game<'a> {
    gdb: &'a mut Gdb,
    base: u64,
    table: &'static Table,
}

fn floats<const N: usize>(data: &[u8]) -> [f32; N] {
    std::array::from_fn(|i| f32::from_le_bytes(std::array::from_fn(|j| data[i * 4 + j])))
}

fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn missing(what: &str) -> io::Error {
    io::Error::other(format!("{what} is not there. Load a save first."))
}

impl Game<'_> {
    fn pointer(&mut self, at: u64) -> io::Result<u64> {
        let data = self.gdb.read_memory(at, 8)?;
        let data: [u8; 8] = data.try_into().map_err(|_| missing("Something"))?;
        match u64::from_le_bytes(data) {
            0 => Err(missing("Something")),
            found => Ok(found),
        }
    }

    fn numbers<const N: usize>(&mut self, at: u64) -> io::Result<[f32; N]> {
        let data = self.gdb.read_memory(at, N * 4)?;
        if data.len() < N * 4 {
            return Err(missing("Something"));
        }
        Ok(floats(&data))
    }

    /// Szene, Komponente 13, Liste der Actors, die immer geladen sind
    fn link(&mut self) -> io::Result<u64> {
        let scene = self.pointer(self.base + self.table.scene)?;
        let scene = self.pointer(scene + 0x1e8)?;
        let parts = self.pointer(scene + 0x58)?;
        let manager = self.pointer(parts + 13 * 8)?;
        let count = self.gdb.read_memory(manager + 0x20, 4)?;
        let count = count.first().copied().unwrap_or(0).min(64);
        let links = self.pointer(manager + 0x28)?;
        for i in 0..u64::from(count) {
            let Ok(data) = self.pointer(links + i * 0x70 + 8) else {
                continue;
            };
            let Ok(actor) = self.pointer(data + 0x40) else {
                continue;
            };
            let Ok(name) = self.pointer(actor + self.table.name) else {
                continue;
            };
            if self
                .gdb
                .read_memory(name, 7)
                .is_ok_and(|n| n == b"Player\0")
            {
                return Ok(actor);
            }
        }
        Err(missing("Link"))
    }

    fn component(&mut self, actor: u64, index: u64) -> io::Result<u64> {
        let list = self.pointer(actor + self.table.components)?;
        self.pointer(list + index * 8)
    }

    /// Adresse vom Zahlenwert, die Herzen stecken jeweils in einer kleinen Kiste
    fn life(&mut self, link: u64, field: u64) -> io::Result<(u64, i32)> {
        let life = self.component(link, 0x5f)?;
        let at = self.pointer(life + field)? + 8;
        let data = self.gdb.read_memory(at, 4)?;
        let data: [u8; 4] = data.try_into().map_err(|_| missing("Link"))?;
        Ok((at, i32::from_le_bytes(data)))
    }

    fn full(&mut self, link: u64) -> io::Result<i32> {
        let all = self.life(link, 0x1838)?.1;
        Ok(all - self.life(link, 0x1848).map_or(0, |l| l.1))
    }

    fn clock(&mut self) -> io::Result<u64> {
        let world = self.pointer(self.base + self.table.world)?;
        self.pointer(world + 0x98)
    }

    fn look(&mut self) -> Live {
        let mut live = Live {
            version: self.table.version,
            ..Live::default()
        };
        if let Ok(link) = self.link() {
            live.position = self.numbers(link + self.table.position).ok();
            let now = self.life(link, 0x1830).map(|l| l.1 as f32 / 4.0);
            let full = self.full(link).map(|l| l as f32 / 4.0);
            live.hearts = now.ok().zip(full.ok());
            if let Ok(player) = self.component(link, 0x75) {
                let at = player + self.table.stamina + 0x74;
                live.stamina = self.numbers::<1>(at).ok().map(|s| s[0]);
            }
        }
        if let Ok(clock) = self.clock() {
            let seconds = self.numbers::<1>(clock + 0x28);
            live.hour = seconds.ok().map(|s| s[0] / 3600.0);
        }
        live
    }

    fn wait(&mut self) -> io::Result<Registers> {
        let start = Instant::now();
        while !self.gdb.poll_stop()? {
            if start.elapsed() > PATIENCE {
                self.gdb.pause()?;
                return Err(io::Error::other("The game did not answer in time."));
            }
            sleep(Duration::from_millis(1));
        }
        if let Some(thread) = self.gdb.stopped.clone() {
            self.gdb.select_thread(&thread)?;
        }
        self.gdb.registers()
    }

    /// Hält am Anfang vom nächsten Bild, da darf man Spielfunktionen aufrufen.
    fn at_frame(
        &mut self,
        known: bool,
        work: impl FnOnce(&mut Caller<'_, '_>) -> io::Result<()>,
    ) -> io::Result<()> {
        let frame = self.base + self.table.frame;
        if !known {
            self.gdb.set_breakpoint(frame, true)?;
        }
        let result = self.on_frame(frame, work);
        if !known {
            self.gdb.set_breakpoint(frame, false)?;
        }
        result
    }

    fn on_frame(
        &mut self,
        frame: u64,
        work: impl FnOnce(&mut Caller<'_, '_>) -> io::Result<()>,
    ) -> io::Result<()> {
        let before = self.gdb.registers()?;
        let before = if before.pc == frame {
            before
        } else {
            self.gdb.resume()?;
            self.wait()?
        };
        if before.pc != frame {
            return Err(io::Error::other(
                "The game stopped at another breakpoint first. Remove it and try again.",
            ));
        }
        let mut caller = Caller {
            game: self,
            frame,
            sp: (before.sp - 0x1000) & !0xf,
        };
        let result = work(&mut caller);
        // alles zurück, das spiel soll davon nix merken
        for (i, value) in before.x.iter().enumerate() {
            if !(19..30).contains(&i) {
                self.gdb.write_register(i, *value)?;
            }
        }
        self.gdb.write_register(31, before.sp)?;
        self.gdb.write_register(32, before.pc)?;
        result
    }
}

struct Caller<'a, 'b> {
    game: &'a mut Game<'b>,
    frame: u64,
    /// Ab hier nach oben ist Platz für eigene Daten
    sp: u64,
}

impl Caller<'_, '_> {
    fn put(&mut self, at: u64, data: &[u8]) -> io::Result<u64> {
        self.game.gdb.write_memory(self.sp + at, data)?;
        Ok(self.sp + at)
    }

    fn call(&mut self, function: u64, args: &[u64]) -> io::Result<u64> {
        for (i, value) in args.iter().take(8).enumerate() {
            self.game.gdb.write_register(i, *value)?;
        }
        let rest = args.get(8..).unwrap_or_default();
        let rest: Vec<u8> = rest.iter().flat_map(|v| v.to_le_bytes()).collect();
        if !rest.is_empty() {
            self.game.gdb.write_memory(self.sp, &rest)?;
        }
        // zurück geht es zum haltepunkt am bildanfang
        self.game.gdb.write_register(30, self.frame)?;
        self.game.gdb.write_register(31, self.sp)?;
        let start = self.game.base + function;
        self.game.gdb.write_register(32, start)?;
        self.game.gdb.resume()?;
        let after = self.game.wait()?;
        if after.pc != self.frame || after.sp != self.sp {
            return Err(io::Error::other(format!(
                "The game stopped somewhere else ({:#x}), this did not work.",
                after.pc
            )));
        }
        Ok(after.x[0])
    }
}

fn spawn(
    caller: &mut Caller<'_, '_>,
    name: &str,
    place: [f32; 3],
    turn: [f32; 9],
) -> io::Result<()> {
    let table = caller.game.table;
    let manager = caller.game.pointer(caller.game.base + table.actors)?;
    let mut text = name.as_bytes().to_vec();
    text.push(0);
    let text = caller.put(0x40, &text)?;
    let name = caller.put(0x20, &text.to_le_bytes())?;
    let result = caller.put(0x28, &[0; 16])?;
    let empty = caller.put(0x38, &[0; 8])?;
    // leere liste mit startwerten, sie zeigt auf ihren eigenen platz
    let mut values = vec![0; 0x400];
    values[0] = 32;
    let start = caller.sp + 0x200;
    values[8..16].copy_from_slice(&(start + 0x14).to_le_bytes());
    caller.put(0x200, &values)?;
    let mut wish = bytes(&place);
    wish.extend(bytes(&turn));
    wish.extend(bytes(&[1.0; 3]));
    wish.resize(0x98, 0);
    wish[0x40..0x48].copy_from_slice(&empty.to_le_bytes());
    wish[0x58..0x60].copy_from_slice(&start.to_le_bytes());
    wish[0x90] = 7;
    let wish = caller.put(0x100, &wish)?;
    let args = [manager, name, wish, 0, 1, 0, 0, 0, 0, result, result + 8];
    if caller.call(table.spawn, &args)? & 1 == 0 {
        return Err(io::Error::other("The game refused to spawn this."));
    }
    Ok(())
}

/// Das Spiel muss angehalten sein und steht danach auch wieder. `known` heißt, am Bildanfang
/// sitzt schon ein eigener Haltepunkt.
pub fn grant(gdb: &mut Gdb, base: u64, known: &[u64], wish: Wish) -> io::Result<Live> {
    let table = TABLES.iter().find(|t| {
        let code = gdb.read_memory(base + t.sign.0, 4);
        code.is_ok_and(|c| c == t.sign.1.to_le_bytes())
    });
    let table = table.ok_or_else(|| {
        let all = TABLES.each_ref().map(|t| t.version).join(", ");
        io::Error::other(format!(
            "This only works with {all}, and the game has to be running."
        ))
    })?;
    let mut game = Game { gdb, base, table };
    let known = known.contains(&(base + table.frame));
    let mut rupees = None;
    match wish {
        Wish::Look => {}
        Wish::Teleport(place) => {
            let link = game.link()?;
            let m: [f32; 9] = game.numbers(link + table.rotation)?;
            let [x, y, z] = place;
            let matrix = [
                m[0], m[1], m[2], x, m[3], m[4], m[5], y, m[6], m[7], m[8], z,
            ];
            game.at_frame(known, |c| {
                let matrix = c.put(0x40, &bytes(&matrix))?;
                c.call(table.set_matrix, &[link, matrix, 0]).map(drop)
            })?;
        }
        Wish::Spawn(name, height) => {
            let link = game.link()?;
            let [x, y, z] = game.numbers(link + table.position)?;
            let turn: [f32; 9] = game.numbers(link + table.rotation)?;
            // 4 meter dahin, wo link gerade hinschaut
            let place = [x + turn[2] * 4.0, y + height, z + turn[8] * 4.0];
            game.at_frame(known, |c| spawn(c, &name, place, turn))?;
        }
        Wish::Hearts(hearts) => {
            let link = game.link()?;
            let full = game.full(link)?;
            let (at, _) = game.life(link, 0x1830)?;
            let new = ((hearts * 4.0) as i32).clamp(1, full.max(1));
            game.gdb.write_memory(at, &new.to_le_bytes())?;
        }
        Wish::Hour(hour) => {
            let clock = game.clock()?;
            let seconds = hour.clamp(0.0, 23.99) * 3600.0;
            game.gdb
                .write_memory(clock + 0x48, &seconds.to_le_bytes())?;
            game.gdb
                .write_memory(clock + 0x4c, &(-1i32).to_le_bytes())?;
            let flags = game.gdb.read_memory(clock + 8, 1)?;
            let flags = flags.first().copied().unwrap_or(0) | 2;
            game.gdb.write_memory(clock + 8, &[flags])?;
        }
        Wish::Weather(weather) => {
            let world = game.pointer(base + table.world)?;
            game.at_frame(known, |c| {
                c.call(table.set_weather, &[world, u64::from(weather), 1])
                    .map(drop)
            })?;
        }
        Wish::Rupees(more) => {
            let manager = game.pointer(base + table.gamedata)?;
            game.at_frame(known, |c| {
                let out = c.put(0x40, &[0; 8])?;
                if c.call(table.get_int, &[manager, out, RUPEES])? & 1 == 0 {
                    return Err(missing("The rupee counter"));
                }
                let data = c.game.gdb.read_memory(out, 4)?;
                let data: [u8; 4] = data.try_into().map_err(|_| missing("The rupee counter"))?;
                let new = i32::from_le_bytes(data).saturating_add(more);
                let new = new.clamp(0, 999_999);
                c.call(table.set_int, &[manager, new as u64, RUPEES])?;
                rupees = Some(new);
                Ok(())
            })?;
        }
    }
    let mut live = game.look();
    live.rupees = rupees;
    Ok(live)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet},
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    use super::*;

    #[test]
    fn numbers_are_the_same_as_in_the_template() {
        let text = include_str!("../../../template/code/source/program/totk.hpp");
        for (name, get) in [
            ("Framework_procCalc", (|t| t.frame) as fn(&Table) -> u64),
            ("SceneModule_sInstance", |t| t.scene),
            ("ActorMgr_sInstance", |t| t.actors),
            ("ActorMgr_requestCreateAsync", |t| t.spawn),
            ("ActorBase_forceSetMatrix", |t| t.set_matrix),
            ("WorldMgr_sInstance", |t| t.world),
            ("WorldMgr_setWeather", |t| t.set_weather),
            ("Gmd_sInstance", |t| t.gamedata),
            ("Gmd_getInt", |t| t.get_int),
            ("Gmd_setInt", |t| t.set_int),
            ("PrimDrawer_begin", |t| t.sign.0),
        ] {
            let both = TABLES.each_ref().map(|t| format!("{:#010x}", get(t)));
            let start = format!("ByVersion {name} ");
            let line = text.lines().find(|l| l.contains(&start)).unwrap();
            assert!(line.contains(&both.join(", ")), "{line}");
        }
        let hash = u64::from(formats::gamedata::hash("PlayerStatus.CurrentRupee"));
        assert_eq!(hash, RUPEES);
        let Some(root) = std::env::var_os("PURAH_TEST_DUMPS") else {
            eprintln!("übersprungen: PURAH_TEST_DUMPS ist nicht gesetzt");
            return;
        };
        for table in &TABLES {
            let main = format!("Dump_{}/ExeFS/main", table.version);
            let nso = symbols::Nso::load(&std::path::Path::new(&root).join(main)).unwrap();
            for other in &TABLES {
                let code = nso.instruction(other.sign.0 as u32);
                assert_eq!(
                    code == Some(other.sign.1),
                    other.version == table.version,
                    "{}",
                    table.version
                );
            }
        }
    }

    const BASE: u64 = 0x800_0000;
    const LINK: u64 = 0x10_0000;

    /// Spielt ein Spiel mit genau den Stellen, die gebraucht werden.
    struct Machine {
        table: &'static Table,
        registers: [u64; 34],
        points: BTreeSet<u64>,
        memory: BTreeMap<u64, u8>,
        rupees: i32,
        calls: Vec<String>,
    }

    impl Machine {
        fn new(table: &'static Table) -> Self {
            let mut m = Self {
                table,
                registers: std::array::from_fn(|i| 0x5000 + i as u64),
                points: BTreeSet::new(),
                memory: BTreeMap::new(),
                rupees: 70,
                calls: Vec::new(),
            };
            m.registers[31] = 0x70_8000;
            m.registers[32] = BASE + 0x40;
            m.put(BASE + table.sign.0, &table.sign.1.to_le_bytes());
            for (at, to) in [
                (BASE + table.scene, 0x20_0000),
                (0x20_0000 + 0x1e8, 0x20_1000),
                (0x20_1000 + 0x58, 0x20_2000),
                (0x20_2000 + 13 * 8, 0x20_3000),
                (0x20_3000 + 0x20, 2),
                (0x20_3000 + 0x28, 0x20_4000),
                (0x20_4000 + 0x70 + 8, 0x20_5000),
                (0x20_5000 + 0x40, LINK),
                (LINK + table.name, 0x20_6000),
                (0x20_6000, u64::from_le_bytes(*b"Player\0\0")),
                (LINK + table.components, 0x20_7000),
                (0x20_7000 + 0x5f * 8, 0x20_8000),
                (0x20_7000 + 0x75 * 8, 0x21_0000),
                (0x20_8000 + 0x1830, 0x22_0000),
                (0x20_8000 + 0x1838, 0x22_0010),
                (0x20_8000 + 0x1848, 0x22_0020),
                (0x22_0008, 7),
                (0x22_0018, 40),
                (0x22_0028, 4),
                (BASE + table.world, 0x23_0000),
                (0x23_0000 + 0x98, 0x23_1000),
                (0x23_1000 + 8, 0x200),
                (BASE + table.gamedata, 0x24_0000),
                (BASE + table.actors, 0x25_0000),
            ] {
                m.put(at, &to.to_le_bytes());
            }
            m.put(LINK + table.position, &bytes(&[1.0, 2.0, 3.0]));
            m.put(
                LINK + table.rotation,
                &bytes(&[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
            );
            m.put(0x23_1000 + 0x28, &bytes(&[21600.0]));
            m
        }

        fn put(&mut self, at: u64, data: &[u8]) {
            for (i, b) in data.iter().enumerate() {
                self.memory.insert(at + i as u64, *b);
            }
        }

        fn get(&self, at: u64, len: u64) -> Vec<u8> {
            (at..at + len)
                .map(|a| self.memory.get(&a).copied().unwrap_or(0))
                .collect()
        }

        fn u64(&self, at: u64) -> u64 {
            u64::from_le_bytes(self.get(at, 8).try_into().unwrap())
        }

        /// Bis zum nächsten Haltepunkt. Jede Spielfunktion macht alle Register kaputt, wie im echten Leben.
        fn run(&mut self) {
            let t = self.table;
            let pc = self.registers[32].wrapping_sub(BASE);
            let x = self.registers;
            if pc == t.set_matrix {
                let m: [f32; 12] = floats(&self.get(x[1], 48));
                assert_eq!((x[0], x[2], m[0], m[5], m[10]), (LINK, 0, 1.0, 1.0, 1.0));
                self.put(LINK + t.position, &bytes(&[m[3], m[7], m[11]]));
            } else if pc == t.set_weather {
                self.calls.push(format!("wetter {} {}", x[1], x[2]));
            } else if pc == t.get_int {
                assert_eq!((x[0], x[2]), (0x24_0000, RUPEES));
                self.put(x[1], &self.rupees.to_le_bytes());
                self.registers[0] = 1;
            } else if pc == t.set_int {
                self.rupees = x[1] as i32;
            } else if pc == t.spawn {
                let name = self.get(self.u64(x[1]), 12);
                let place: [f32; 3] = floats(&self.get(x[2], 12));
                let list = self.u64(x[2] + 0x58);
                assert_eq!(self.u64(list), 32);
                assert_eq!(self.u64(list + 8), list + 0x14);
                assert_eq!(self.get(self.u64(x[2] + 0x40), 1), [0]);
                assert_eq!(self.get(x[2] + 0x90, 1), [7]);
                assert_eq!((x[0], x[3], x[4]), (0x25_0000, 0, 1));
                assert!(self.u64(x[31] + 8) > x[31] && self.u64(x[31]) == 0);
                let name = String::from_utf8_lossy(&name).into_owned();
                self.calls.push(format!("{name} {place:?}"));
                self.registers[0] = 1;
            } else {
                assert_eq!(self.registers[31], 0x70_8000);
                if self.points.is_empty() {
                    // beim trennen lässt der client das spiel einfach weiterlaufen
                    return;
                }
                self.registers[32] = BASE + t.frame;
                assert!(self.points.contains(&self.registers[32]));
                return;
            }
            assert_eq!(x[31] % 16, 0);
            self.registers[1..19].fill(0xdead);
            self.registers[32] = x[30];
            assert!(self.points.contains(&x[30]));
        }

        fn answer(&mut self, command: &str) -> String {
            let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
            let number = |t: &str| u64::from_str_radix(t, 16).unwrap();
            let (first, rest) = command.split_at(1);
            match first {
                "?" => "T05thread:1;".into(),
                "g" => hex(&self.registers.map(u64::to_le_bytes).concat()),
                "Z" | "z" => {
                    let at = number(rest.split(',').nth(1).unwrap());
                    let ok = if first == "Z" {
                        self.points.insert(at)
                    } else {
                        self.points.remove(&at)
                    };
                    assert!(ok);
                    "OK".into()
                }
                "c" => {
                    self.run();
                    "T05thread:1;".into()
                }
                "m" => {
                    let (at, len) = rest.split_once(',').unwrap();
                    hex(&self.get(number(at), number(len)))
                }
                "M" => {
                    let (place, data) = rest.split_once(':').unwrap();
                    let at = number(place.split(',').next().unwrap());
                    let data: Vec<u8> = (0..data.len() / 2)
                        .map(|i| number(&data[i * 2..i * 2 + 2]) as u8)
                        .collect();
                    self.put(at, &data);
                    "OK".into()
                }
                "P" => {
                    let (n, value) = rest.split_once('=').unwrap();
                    self.registers[number(n) as usize] = number(value).swap_bytes();
                    "OK".into()
                }
                "H" => "OK".into(),
                _ => String::new(),
            }
        }
    }

    fn serve(listener: TcpListener, mut machine: Machine) -> Machine {
        let (mut stream, _) = listener.accept().unwrap();
        let (mut data, mut chunk) = (Vec::new(), [0; 4096]);
        while let Ok(n @ 1..) = stream.read(&mut chunk) {
            data.extend(&chunk[..n]);
            while let Some(end) = data.iter().position(|b| *b == b'#') {
                if data.len() < end + 3 {
                    break;
                }
                let start = data.iter().position(|b| *b == b'$').unwrap();
                let command = String::from_utf8(data[start + 1..end].to_vec()).unwrap();
                data.drain(..end + 3);
                let reply = machine.answer(&command);
                // kann schon getrennt sein
                let _ = write!(stream, "+${reply}#00");
            }
        }
        machine
    }

    #[test]
    fn the_game_is_changed_and_left_as_it_was() {
        for table in &TABLES {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let machine = Machine::new(table);
            let server = thread::spawn(move || serve(listener, machine));
            let mut gdb = Gdb::connect(port).unwrap();
            let mut ask = |wish| grant(&mut gdb, BASE, &[], wish);
            let live = ask(Wish::Look).unwrap();
            assert_eq!(live.version, table.version);
            assert_eq!(live.position, Some([1.0, 2.0, 3.0]));
            assert_eq!(live.hearts, Some((1.75, 9.0)));
            assert_eq!(live.hour, Some(6.0));
            let live = ask(Wish::Teleport([10.0, -20.0, 30.5])).unwrap();
            assert_eq!(live.position, Some([10.0, -20.0, 30.5]));
            assert_eq!(ask(Wish::Rupees(-100)).unwrap().rupees, Some(0));
            assert_eq!(ask(Wish::Rupees(25)).unwrap().rupees, Some(25));
            ask(Wish::Weather(7)).unwrap();
            ask(Wish::Spawn("Item_Fruit_A".into(), 1.0)).unwrap();
            let live = ask(Wish::Hearts(50.0)).unwrap();
            assert_eq!(live.hearts, Some((9.0, 9.0)));
            assert_eq!(live.stamina, Some(0.0));
            ask(Wish::Hour(12.5)).unwrap();
            assert!(grant(&mut gdb, 0x1000, &[], Wish::Look).is_err());
            drop(gdb);
            let m = server.join().unwrap();
            assert!(m.points.is_empty());
            assert_eq!(m.rupees, 25);
            let apple = "Item_Fruit_A [10.0, -19.0, 34.5]";
            assert_eq!(m.calls, ["wetter 7 1", apple]);
            assert_eq!(floats(&m.get(0x23_1000 + 0x48, 4)), [45000.0]);
            assert_eq!(m.u64(0x23_1000 + 8), 0x202);
            let mut wanted: [u64; 34] = std::array::from_fn(|i| 0x5000 + i as u64);
            wanted[31] = 0x70_8000;
            wanted[32] = BASE + table.frame;
            assert_eq!(m.registers, wanted);
        }
    }
}
