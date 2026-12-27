use crate::attributes::{self, Vertices};
use crate::bits::{Bits, Frame};
use crate::groups::{Groups, Repeats};
use crate::index::Indices;
use crate::tables::{Streams, unpack};
use crate::zstd::Zstd;

enum Stage {
    Start,
    PlainIndices,
    PlainVertices,
    Indices,
    Repeats,
    Attributes,
}

pub struct Codec {
    stage: Stage,
    zstd: Zstd,
    streams: Streams,
    index: Indices,
    groups: Groups,
    vertices: Vertices,
    align: usize,
    has_index: bool,
    repeats: Option<Repeats>,
    count: u32,
    done: u32,
    step: u32,
    formats: Vec<(usize, usize, usize)>,
    local: Vec<usize>,
    widest: u32,
    plain_from: usize,
    pub index_out: Vec<u8>,
}

fn u24(data: &[u8]) -> usize {
    usize::from(data[0]) | usize::from(data[1]) << 8 | usize::from(data[2]) << 16
}

pub fn decode(
    data: &[u8],
    sizes: [usize; 2],
    aligns: [usize; 2],
    codec: u16,
    first: &[u8],
) -> (Vec<u8>, Vec<u8>) {
    assert!(codec & 3 == 2, "this codec is not supported");
    let mut codec = Codec::new(sizes, aligns);
    let mut next = [u24(first), u24(&first[3..])];
    let mut rest = data;
    while next != [0, 0] {
        let [first, second] = next;
        let part: std::rc::Rc<[u8]> = rest[..first + second].into();
        rest = &rest[first + second..];
        let (middle, end) = (first as isize, (first + second) as isize);
        let mut frame = Frame {
            pos: 0,
            bits: [
                Bits::new(part.clone(), middle - 8, false),
                Bits::new(part.clone(), middle, true),
                Bits::new(part.clone(), end - 8, false),
            ],
            data: part,
        };
        next = [
            frame.number_low_first() as usize,
            frame.number_low_first() as usize,
        ];
        codec.frame(&mut frame);
    }
    codec.index_out.truncate(sizes[0]);
    codec.vertices.data.truncate(sizes[1]);
    (codec.index_out, codec.vertices.data)
}

impl Codec {
    fn new(sizes: [usize; 2], aligns: [usize; 2]) -> Self {
        Self {
            stage: Stage::Start,
            zstd: Zstd::default(),
            streams: Streams::default(),
            index: Indices::new(aligns[0]),
            groups: Groups::default(),
            vertices: Vertices::new(sizes[1]),
            align: aligns[1].max(1),
            has_index: false,
            repeats: None,
            count: 0,
            done: 0,
            step: 0,
            formats: Vec::new(),
            local: Vec::new(),
            widest: 0,
            plain_from: 0,
            index_out: vec![0; sizes[0] + 16],
        }
    }

    fn header(&mut self, frame: &mut Frame) {
        self.has_index = self.index.header(frame);
        self.count = frame.number();
        self.done = 0;
        let info = frame.bits[0].read(5);
        let (attributes, plain) = ((info & 15) as usize, info >> 4 == 1);
        let from = self.vertices.end;
        let mut end = from;
        let count = self.count as usize;
        let size =
            |stride: usize, extra: usize| (extra + stride * count).next_multiple_of(self.align);
        if attributes > 0 {
            self.formats.clear();
            self.local.clear();
            self.vertices.flags.clear();
            self.vertices.offsets.clear();
            self.widest = 0;
            let mut stride = usize::from(frame.byte());
            let mut extra = usize::from(frame.byte());
            let (mut bit, mut byte) = (0u32, 0usize);
            for i in 0..attributes {
                let flags = frame.bits[0].read(11);
                let components = (flags & 3) + 1;
                let width = (flags >> 4 & 31) + 1;
                let container = flags >> 9;
                let whole = u32::MAX << (3 + container);
                let offset = byte + ((bit & whole) >> 3) as usize;
                self.widest = self.widest.max(components * width);
                self.vertices.flags.push(
                    components
                        | container << 3
                        | width << 8
                        | (bit & !whole) << 16
                        | (stride as u32) << 24,
                );
                self.local.push(offset);
                self.vertices.offsets.push(end + offset);
                if flags >> 3 & 1 == 1 {
                    self.formats.push((stride, extra, i));
                    end += size(stride, extra);
                    stride = frame.byte().into();
                    extra = frame.byte().into();
                    (bit, byte) = (0, 0);
                } else {
                    bit += components * width;
                    if flags >> 2 & 1 == 1 {
                        byte += bit.div_ceil(8) as usize;
                        bit = 0;
                    }
                }
            }
            self.formats.push((stride, extra, attributes - 1));
            end += size(stride, extra);
        } else {
            let mut i = 0;
            for &(stride, extra, last) in &self.formats {
                while i <= last {
                    self.vertices.offsets[i] = end + self.local[i];
                    i += 1;
                }
                end += size(stride, extra);
            }
        }
        self.vertices.end = end;
        self.step = if self.widest < 0x60 { 1 << 15 } else { 1 << 14 };
        self.repeats = None;
        self.plain_from = from;
        self.stage = if plain {
            Stage::PlainIndices
        } else {
            if frame.bits[0].read(1) == 1 {
                self.repeats = Some(Repeats::new(self.count));
            }
            Stage::Indices
        };
    }

    fn frame(&mut self, frame: &mut Frame) {
        let mut blocks = frame.number();
        while blocks > 0 {
            let part = self.step.min(self.count - self.done);
            match self.stage {
                Stage::Start => self.header(frame),
                Stage::PlainIndices => {
                    if self.has_index {
                        let mut copied = 0;
                        while copied < self.count {
                            self.index.unpack(
                                frame,
                                &mut self.zstd,
                                &mut self.index_out,
                                self.count,
                                None,
                                copied,
                                self.step.min(self.count),
                            );
                            copied += self.step;
                        }
                    }
                    self.zstd.forget_offsets();
                    self.stage = if self.plain_from < self.vertices.end {
                        Stage::PlainVertices
                    } else {
                        Stage::Start
                    };
                }
                Stage::PlainVertices => {
                    let size = (self.vertices.end - self.plain_from).min(0x20000);
                    let full = self.vertices.data.len();
                    self.vertices.data.truncate(self.plain_from);
                    unpack(&mut self.zstd, frame, &mut self.vertices.data, size);
                    self.vertices.data.resize(full, 0);
                    self.plain_from += size;
                    if self.plain_from == self.vertices.end {
                        self.stage = Stage::Start;
                    }
                }
                Stage::Indices => {
                    let wanted = frame.bits[0].read(1) == 1;
                    self.vertices.links = vec![0; if wanted { part as usize } else { 0 }];
                    if self.has_index {
                        self.index.unpack(
                            frame,
                            &mut self.zstd,
                            &mut self.index_out,
                            self.count,
                            wanted.then_some(&mut self.vertices.links[..]),
                            self.done,
                            part,
                        );
                    }
                    self.stage = Stage::Repeats;
                }
                Stage::Repeats => {
                    self.vertices.repeats = match &mut self.repeats {
                        Some(repeats) => repeats.table(
                            frame,
                            &mut self.streams,
                            &mut self.zstd,
                            self.done,
                            part as usize,
                        ),
                        None => Vec::new(),
                    };
                    self.vertices.first = self.done as usize;
                    self.vertices.current = 0;
                    self.groups.start(
                        frame,
                        &mut self.streams,
                        &mut self.zstd,
                        self.vertices.flags.len(),
                    );
                    self.stage = Stage::Attributes;
                }
                Stage::Attributes => {
                    let flags = self.vertices.flags[self.vertices.current];
                    let (groups, plain) = self.groups.next(
                        frame,
                        &mut self.streams,
                        &mut self.zstd,
                        flags,
                        part as usize,
                    );
                    attributes::decode(
                        frame,
                        &mut self.streams,
                        &mut self.zstd,
                        &mut self.vertices,
                        &groups,
                        plain,
                    );
                    self.vertices.current += 1;
                    if self.vertices.current == self.vertices.flags.len() {
                        self.done += part;
                        self.stage = if self.done == self.count {
                            Stage::Start
                        } else {
                            Stage::Indices
                        };
                    }
                }
            }
            blocks -= 1;
        }
    }
}
