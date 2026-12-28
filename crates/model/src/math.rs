pub type Vec3 = [f32; 3];
/// Zeilenweise, die letzte Zeile ist immer 0 0 0 1
pub type Matrix = [[f32; 4]; 3];

pub const IDENTITY: Matrix = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

pub fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            let sum: f32 = (0..3).map(|k| a[row][k] * b[k][column]).sum();
            sum + if column == 3 { a[row][3] } else { 0.0 }
        })
    })
}

pub fn point(m: &Matrix, p: Vec3) -> Vec3 {
    std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
}

pub fn direction(m: &Matrix, p: Vec3) -> Vec3 {
    std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2])
}

pub fn normalize(v: Vec3) -> Vec3 {
    let length = dot(v, v).sqrt();
    if length > 1e-20 {
        v.map(|part| part / length)
    } else {
        v
    }
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] - b[i])
}

pub fn distance(a: Vec3, b: Vec3) -> f32 {
    let way = sub(a, b);
    dot(way, way).sqrt()
}

pub fn invert(m: &Matrix) -> Matrix {
    let [a, b, c] = m.map(|row| [row[0], row[1], row[2]]);
    let determinant = dot(a, cross(b, c));
    let scale = if determinant.abs() > 1e-20 {
        1.0 / determinant
    } else {
        0.0
    };
    let columns = [cross(b, c), cross(c, a), cross(a, b)].map(|v| v.map(|part| part * scale));
    let moved = [m[0][3], m[1][3], m[2][3]];
    std::array::from_fn(|row| {
        let line = [columns[0][row], columns[1][row], columns[2][row]];
        [line[0], line[1], line[2], -dot(line, moved)]
    })
}

pub fn from_euler(r: Vec3) -> [f32; 4] {
    let [(sx, cx), (sy, cy), (sz, cz)] = r.map(|angle| (angle * 0.5).sin_cos());
    [
        sx * cy * cz - cx * sy * sz,
        cx * sy * cz + sx * cy * sz,
        cx * cy * sz - sx * sy * cz,
        cx * cy * cz + sx * sy * sz,
    ]
}

pub fn to_euler(q: [f32; 4]) -> Vec3 {
    let m = compose([1.0; 3], q, [0.0; 3]);
    let y = (-m[2][0]).clamp(-1.0, 1.0).asin();
    if m[2][0].abs() < 0.999_999 {
        [m[2][1].atan2(m[2][2]), y, m[1][0].atan2(m[0][0])]
    } else {
        [(-m[1][2]).atan2(m[1][1]), y, 0.0]
    }
}

/// Aus einer Drehung ohne Größe
pub fn to_quaternion(m: &Matrix) -> [f32; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
            s / 4.0,
        ]
    } else {
        let i = (0..3).max_by(|&a, &b| m[a][a].total_cmp(&m[b][b]));
        let i = i.unwrap_or(0);
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let s = (1.0 + m[i][i] - m[j][j] - m[k][k]).max(1e-12).sqrt() * 2.0;
        let mut q = [0.0; 4];
        q[i] = s / 4.0;
        q[j] = (m[j][i] + m[i][j]) / s;
        q[k] = (m[k][i] + m[i][k]) / s;
        q[3] = (m[k][j] - m[j][k]) / s;
        q
    };
    let length = q.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-12);
    q.map(|v| v / length)
}

pub fn compose(scale: Vec3, q: [f32; 4], moved: Vec3) -> Matrix {
    let [x, y, z, w] = q;
    let turned = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    std::array::from_fn(|i| {
        let row = turned[i];
        [
            row[0] * scale[0],
            row[1] * scale[1],
            row[2] * scale[2],
            moved[i],
        ]
    })
}
