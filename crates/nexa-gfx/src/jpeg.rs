//! ★ JPEG 디코더(기저 SOF0/SOF1 · 프로그레시브 SOF2 · 8비트 · 허프만) — 외부 crate 0(DR-3). LOB 이미지 **미리보기**용(docs/87 §5-1 · T-237).
//! 지원 = 회색 1성분 · YCbCr 3성분(서브샘플링 h/v 1~2 · 최근접 업샘플) · 재시작 간격(DRI/RSTn) · APPn/COM 건너뜀.
//! 프로그레시브 = 스캔 여러 번을 계수 버퍼(블록마다 지그재그 순 64 · i16)에 쌓고 끝에 한 번 IDCT — 스펙트럼 선택(Ss/Se) ·
//!   연속 근사(Ah/Al)의 DC 첫/정제 · AC 첫/정제 · EOB 런 · 비인터리브 스캔의 블록 격자. 기저는 종전처럼 블록마다 바로 풀어 버퍼가 없다.
//! 미지원 = 산술 부호(SOF9~) · 12비트 · CMYK/YCCK 4성분 · 계층/무손실 — 오류 문구로 안내.
//! 정확도 = 부동소수 분리 IDCT(미리보기 품질 · 표준 참조 IDCT와 ±1 이내).

use crate::surface::IconImage;

/// SOF에서 (가로, 세로)만 읽는다(전체 풀이 없이).
pub fn dimensions(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = b[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if m == 0xD8 || m == 0x01 || (0xD0..=0xD7).contains(&m) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if (0xC0..=0xCF).contains(&m) && m != 0xC4 && m != 0xC8 && m != 0xCC {
            if i + 9 > b.len() {
                return None;
            }
            let h = u16::from_be_bytes([b[i + 5], b[i + 6]]);
            let w = u16::from_be_bytes([b[i + 7], b[i + 8]]);
            return Some((u32::from(w), u32::from(h)));
        }
        i += 2 + len;
    }
    None
}

#[derive(Clone, Default)]
struct Huff {
    /// 길이별 최대 코드(없으면 -1) · 첫 코드 · 값 표 시작.
    maxcode: [i32; 17],
    mincode: [i32; 17],
    valptr: [usize; 17],
    vals: Vec<u8>,
}

impl Huff {
    fn build(counts: &[u8; 16], vals: Vec<u8>) -> Huff {
        let mut h = Huff {
            vals,
            ..Huff::default()
        };
        let mut code = 0i32;
        let mut k = 0usize;
        for l in 1..=16 {
            let n = counts[l - 1] as usize;
            if n == 0 {
                h.maxcode[l] = -1;
            } else {
                h.valptr[l] = k;
                h.mincode[l] = code;
                code += n as i32;
                k += n;
                h.maxcode[l] = code - 1;
            }
            code <<= 1;
        }
        h
    }
}

#[derive(Clone, Copy, Default)]
struct Comp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    /// SOS에서.
    td: usize,
    ta: usize,
}

/// 엔트로피 구간 비트 읽기(0xFF00 채움 제거 · 마커를 만나면 0비트를 공급하고 멈춘다).
struct Bits<'a> {
    b: &'a [u8],
    pos: usize,
    buf: u32,
    cnt: u32,
    /// 마커에 닿았다(RSTn 등) — 그 위치.
    marker: Option<usize>,
}

impl<'a> Bits<'a> {
    fn new(b: &'a [u8], pos: usize) -> Self {
        Bits {
            b,
            pos,
            buf: 0,
            cnt: 0,
            marker: None,
        }
    }
    fn fill(&mut self) {
        while self.cnt <= 24 {
            let byte = if self.marker.is_some() || self.pos >= self.b.len() {
                0
            } else {
                let c = self.b[self.pos];
                if c == 0xFF {
                    let next = self.b.get(self.pos + 1).copied().unwrap_or(0xD9);
                    if next == 0x00 {
                        self.pos += 2;
                        c
                    } else if next == 0xFF {
                        // 채움 0xFF — 건너뛴다.
                        self.pos += 1;
                        continue;
                    } else {
                        self.marker = Some(self.pos);
                        0
                    }
                } else {
                    self.pos += 1;
                    c
                }
            };
            self.buf |= u32::from(byte) << (24 - self.cnt);
            self.cnt += 8;
        }
    }
    fn bit(&mut self) -> u32 {
        if self.cnt == 0 {
            self.fill();
        }
        let v = self.buf >> 31;
        self.buf <<= 1;
        self.cnt -= 1;
        v
    }
    fn bits(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        if self.cnt < n {
            self.fill();
        }
        let v = self.buf >> (32 - n);
        self.buf <<= n;
        self.cnt -= n;
        v
    }
    /// 재시작: 바이트 정렬 · RSTn 마커를 지나간다.
    fn restart(&mut self) -> Result<(), String> {
        self.buf = 0;
        self.cnt = 0;
        let at = match self.marker.take() {
            Some(p) => p,
            None => {
                // 마커까지 바이트를 찾는다(패딩 뒤).
                let mut p = self.pos;
                while p + 1 < self.b.len() && !(self.b[p] == 0xFF && self.b[p + 1] != 0x00) {
                    p += 1;
                }
                p
            }
        };
        let m = self.b.get(at + 1).copied().unwrap_or(0);
        if !(0xD0..=0xD7).contains(&m) {
            return Err(format!("jpeg: expected RST marker, found {m:02X}"));
        }
        self.pos = at + 2;
        Ok(())
    }
    fn decode(&mut self, h: &Huff) -> Result<u8, String> {
        let mut code = 0i32;
        for l in 1..=16 {
            code = (code << 1) | self.bit() as i32;
            if h.maxcode[l] >= 0 && code <= h.maxcode[l] {
                let idx = h.valptr[l] + (code - h.mincode[l]) as usize;
                return h
                    .vals
                    .get(idx)
                    .copied()
                    .ok_or_else(|| "jpeg: huffman table".to_string());
            }
        }
        Err("jpeg: bad huffman code".into())
    }
    /// 크기 s의 값 받기 + 부호 확장(F.2.2.1 EXTEND).
    fn receive_extend(&mut self, s: u32) -> i32 {
        if s == 0 {
            return 0;
        }
        let v = self.bits(s) as i32;
        if v < (1 << (s - 1)) {
            v - (1 << s) + 1
        } else {
            v
        }
    }
}

const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// 분리 IDCT의 코사인 표 c[u][x] = C(u)/2 · cos((2x+1)uπ/16).
fn idct_table() -> [[f32; 8]; 8] {
    let mut t = [[0f32; 8]; 8];
    for (u, row) in t.iter_mut().enumerate() {
        let cu = if u == 0 {
            std::f32::consts::FRAC_1_SQRT_2
        } else {
            1.0
        };
        for (x, v) in row.iter_mut().enumerate() {
            *v = cu / 2.0 * (((2 * x + 1) as f32) * (u as f32) * std::f32::consts::PI / 16.0).cos();
        }
    }
    t
}

/// 8×8 블록 IDCT(입력 = 역양자화된 자연 순서 계수) → 0..255.
fn idct8x8(coef: &[f32; 64], t: &[[f32; 8]; 8], out: &mut [u8; 64]) {
    let mut tmp = [0f32; 64];
    // 행 방향(u → x).
    for y in 0..8 {
        for x in 0..8 {
            let mut s = 0f32;
            for u in 0..8 {
                s += t[u][x] * coef[y * 8 + u];
            }
            tmp[y * 8 + x] = s;
        }
    }
    // 열 방향(v → y).
    for x in 0..8 {
        for y in 0..8 {
            let mut s = 0f32;
            for v in 0..8 {
                s += t[v][y] * tmp[v * 8 + x];
            }
            out[y * 8 + x] = (s + 128.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// 프레임 격자 — 가장 큰 표본 비율과 MCU 수.
#[derive(Clone, Copy)]
struct Geom {
    hmax: usize,
    vmax: usize,
    mcus_x: usize,
    mcus_y: usize,
}

/// 성분 검사 + 격자. 성분이 하나면 표본 비율은 뜻이 없다(스캔이 늘 비인터리브 = MCU 가 블록 하나 · A.2.2) → 1×1 로 본다.
fn geometry(comps: &mut [Comp], w: u32, h: u32) -> Result<Geom, String> {
    if comps.len() != 1 && comps.len() != 3 {
        return Err(format!(
            "jpeg: {} components (CMYK/YCCK) are not supported",
            comps.len()
        ));
    }
    if comps
        .iter()
        .any(|c| c.h == 0 || c.v == 0 || c.h > 4 || c.v > 4)
    {
        return Err("jpeg: sampling factors".into());
    }
    if comps.len() == 1 {
        comps[0].h = 1;
        comps[0].v = 1;
    }
    let hmax = comps.iter().map(|c| c.h).max().unwrap_or(1);
    let vmax = comps.iter().map(|c| c.v).max().unwrap_or(1);
    Ok(Geom {
        hmax,
        vmax,
        mcus_x: (w as usize).div_ceil(8 * hmax),
        mcus_y: (h as usize).div_ceil(8 * vmax),
    })
}

/// 프로그레시브 스캔 머리(SOS).
struct Scan {
    /// 이 스캔에 든 성분(프레임 성분 번호 · 나온 순서).
    comps: Vec<usize>,
    /// 스펙트럼 선택(지그재그 자리 처음 · 끝).
    ss: usize,
    se: usize,
    /// 연속 근사(앞 스캔의 비트 자리 · 이번 비트 자리) — `ah == 0` = 첫 스캔.
    ah: u32,
    al: u32,
}

/// 엔트로피 구간 뒤의 다음 마커 자리(RSTn · 채움 0xFF · 0xFF00 은 지나간다) — 없으면 끝.
fn next_marker(b: &[u8], mut p: usize) -> usize {
    while p + 1 < b.len() {
        if b[p] == 0xFF {
            let m = b[p + 1];
            if m != 0x00 && m != 0xFF && !(0xD0..=0xD7).contains(&m) {
                return p;
            }
        }
        p += 1;
    }
    b.len()
}

/// 정제 비트 하나(G.1.2.3): 이미 0 이 아닌 계수는 비트가 1 이면 이번 자리를 크기 쪽으로 더한다.
fn refine_bit(br: &mut Bits<'_>, c: &mut i16, p1: i16, m1: i16) {
    if br.bit() == 1 && (*c & p1) == 0 {
        *c = if *c >= 0 {
            c.wrapping_add(p1)
        } else {
            c.wrapping_add(m1)
        };
    }
}

/// 프로그레시브 스캔의 블록 하나(계수 = 지그재그 순 64 · 역양자화 전).
fn prog_block(
    br: &mut Bits<'_>,
    blk: &mut [i16],
    c: &Comp,
    sc: &Scan,
    pred: &mut i32,
    eobrun: &mut u32,
    (dc, ac): (&[Huff; 4], &[Huff; 4]),
) -> Result<(), String> {
    let clamp16 = |v: i32| v.clamp(-32768, 32767) as i16;
    if sc.ss == 0 {
        // DC: 첫 스캔 = 차분 값(Al 만큼 올림) · 정제 = 비트 하나.
        if sc.ah == 0 {
            let s = u32::from(br.decode(&dc[c.td])?);
            if s > 16 {
                return Err("jpeg: DC size".into());
            }
            *pred = pred.wrapping_add(br.receive_extend(s));
            blk[0] = clamp16(pred.wrapping_mul(1 << sc.al));
        } else if br.bit() == 1 {
            blk[0] |= 1 << sc.al;
        }
        return Ok(());
    }
    if sc.ah == 0 {
        // AC 첫 스캔(G.1.2.2): EOB 런이 남았으면 이 블록의 띠는 전부 0.
        if *eobrun > 0 {
            *eobrun -= 1;
            return Ok(());
        }
        let mut k = sc.ss;
        while k <= sc.se {
            let rs = br.decode(&ac[c.ta])?;
            let r = (rs >> 4) as usize;
            let s = u32::from(rs & 15);
            if s == 0 {
                if r < 15 {
                    *eobrun = (1u32 << r) - 1;
                    if r > 0 {
                        *eobrun += br.bits(r as u32);
                    }
                    break;
                }
                k += 16;
                continue;
            }
            k += r;
            if k > sc.se {
                return Err("jpeg: AC run past band".into());
            }
            blk[k] = clamp16(br.receive_extend(s).wrapping_mul(1 << sc.al));
            k += 1;
        }
        return Ok(());
    }
    // AC 정제(G.1.2.3): 새로 0 이 아니게 되는 계수(±1 · Al 자리)와, 이미 0 이 아닌 계수의 정제 비트가 섞여 온다.
    let p1: i16 = 1 << sc.al;
    let m1: i16 = (-1i16) << sc.al;
    let mut k = sc.ss;
    if *eobrun == 0 {
        while k <= sc.se {
            let rs = br.decode(&ac[c.ta])?;
            let mut r = (rs >> 4) as usize;
            let s = rs & 15;
            let mut val = 0i16;
            if s != 0 {
                if s != 1 {
                    return Err("jpeg: AC refinement".into());
                }
                val = if br.bit() == 1 { p1 } else { m1 };
            } else if r != 15 {
                *eobrun = 1u32 << r;
                if r > 0 {
                    *eobrun += br.bits(r as u32);
                }
                break;
            }
            // 0 인 계수를 r 개 지나며(지나는 길의 0 이 아닌 계수는 정제) 새 값이 들어갈 0 자리에서 멈춘다.
            while k <= sc.se {
                if blk[k] != 0 {
                    refine_bit(br, &mut blk[k], p1, m1);
                } else {
                    if r == 0 {
                        break;
                    }
                    r -= 1;
                }
                k += 1;
            }
            if val != 0 {
                if k > sc.se {
                    return Err("jpeg: AC run past band".into());
                }
                blk[k] = val;
            }
            k += 1;
        }
    }
    if *eobrun > 0 {
        // 띠의 나머지: 0 이 아닌 계수만 정제.
        while k <= sc.se {
            if blk[k] != 0 {
                refine_bit(br, &mut blk[k], p1, m1);
            }
            k += 1;
        }
        *eobrun -= 1;
    }
    Ok(())
}

/// 프로그레시브 스캔 하나를 계수 버퍼에 쌓는다 → 다음 마커 자리. 성분이 하나인 스캔 = 비인터리브(그 성분의 실제 블록 격자 ·
/// MCU = 블록 하나) · 여럿 = 인터리브(DC 스캔만 · MCU 격자).
#[allow(clippy::too_many_arguments)]
fn prog_scan(
    b: &[u8],
    start: usize,
    sc: &Scan,
    comps: &[Comp],
    g: &Geom,
    (w, h): (u32, u32),
    (dc, ac): (&[Huff; 4], &[Huff; 4]),
    restart_interval: usize,
    coefs: &mut [Vec<i16>],
) -> Result<usize, String> {
    let mut br = Bits::new(b, start);
    let mut preds = [0i32; 4];
    let mut eobrun = 0u32;
    let single = sc.comps.len() == 1;
    let (units_x, units_y) = if single {
        let c = &comps[sc.comps[0]];
        (
            (w as usize * c.h).div_ceil(g.hmax).div_ceil(8),
            (h as usize * c.v).div_ceil(g.vmax).div_ceil(8),
        )
    } else {
        (g.mcus_x, g.mcus_y)
    };
    for unit in 0..units_x * units_y {
        if restart_interval > 0 && unit > 0 && unit % restart_interval == 0 {
            br.restart()?;
            preds = [0; 4];
            eobrun = 0;
        }
        let (ux, uy) = (unit % units_x, unit / units_x);
        if single {
            let ci = sc.comps[0];
            let c = &comps[ci];
            let off = (uy * g.mcus_x * c.h + ux) * 64;
            prog_block(
                &mut br,
                &mut coefs[ci][off..off + 64],
                c,
                sc,
                &mut preds[ci],
                &mut eobrun,
                (dc, ac),
            )?;
        } else {
            for &ci in &sc.comps {
                let c = &comps[ci];
                let bw = g.mcus_x * c.h;
                for by in 0..c.v {
                    for bx in 0..c.h {
                        let off = ((uy * c.v + by) * bw + ux * c.h + bx) * 64;
                        prog_block(
                            &mut br,
                            &mut coefs[ci][off..off + 64],
                            c,
                            sc,
                            &mut preds[ci],
                            &mut eobrun,
                            (dc, ac),
                        )?;
                    }
                }
            }
        }
    }
    Ok(next_marker(b, br.marker.unwrap_or(br.pos)))
}

/// JPEG(기저 · 프로그레시브) → RGBA. `max_pixels`는 호출자가 SOF 뒤 검사한다(`check` 콜백).
pub fn decode(
    b: &[u8],
    check: &dyn Fn(u32, u32) -> Result<(), String>,
) -> Result<IconImage, String> {
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return Err("jpeg: not a JPEG (no SOI)".into());
    }
    let mut qt: [[u16; 64]; 4] = [[0; 64]; 4];
    let mut dc: [Huff; 4] = Default::default();
    let mut ac: [Huff; 4] = Default::default();
    let mut comps: Vec<Comp> = Vec::new();
    let (mut w, mut h) = (0u32, 0u32);
    let mut restart_interval = 0usize;
    let mut i = 2usize;
    let mut sos: Option<usize> = None;
    // 프로그레시브(SOF2): 격자 · 성분별 계수 버퍼(첫 스캔 때 잡는다) · 읽은 스캔 수.
    let mut progressive = false;
    let mut geom: Option<Geom> = None;
    let mut coefs: Vec<Vec<i16>> = Vec::new();
    let mut scans = 0usize;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = b[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if m == 0xD8 || (0xD0..=0xD7).contains(&m) || m == 0x01 {
            i += 2;
            continue;
        }
        if m == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        let seg = b
            .get(i + 4..i + 2 + len)
            .ok_or_else(|| "jpeg: truncated segment".to_string())?;
        match m {
            0xC0..=0xC2 => {
                progressive = m == 0xC2;
                if seg.len() < 6 || seg[0] != 8 {
                    return Err("jpeg: only 8-bit precision is supported".into());
                }
                h = u32::from(u16::from_be_bytes([seg[1], seg[2]]));
                w = u32::from(u16::from_be_bytes([seg[3], seg[4]]));
                let n = seg[5] as usize;
                if seg.len() < 6 + 3 * n {
                    return Err("jpeg: SOF".into());
                }
                comps = (0..n)
                    .map(|k| Comp {
                        id: seg[6 + 3 * k],
                        h: (seg[7 + 3 * k] >> 4) as usize,
                        v: (seg[7 + 3 * k] & 15) as usize,
                        tq: (seg[8 + 3 * k] & 3) as usize,
                        td: 0,
                        ta: 0,
                    })
                    .collect();
                if w == 0 || h == 0 {
                    return Err("jpeg: empty image".into());
                }
                check(w, h)?;
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return Err("jpeg: lossless/hierarchical/arithmetic JPEG is not supported".into())
            }
            0xC4 => {
                let mut p = 0;
                while p + 17 <= seg.len() {
                    let tc = seg[p] >> 4;
                    let th = (seg[p] & 15) as usize;
                    let mut counts = [0u8; 16];
                    counts.copy_from_slice(&seg[p + 1..p + 17]);
                    let total: usize = counts.iter().map(|&c| c as usize).sum();
                    let vals = seg
                        .get(p + 17..p + 17 + total)
                        .ok_or_else(|| "jpeg: DHT".to_string())?
                        .to_vec();
                    if th > 3 {
                        return Err("jpeg: DHT id".into());
                    }
                    if tc == 0 {
                        dc[th] = Huff::build(&counts, vals);
                    } else {
                        ac[th] = Huff::build(&counts, vals);
                    }
                    p += 17 + total;
                }
            }
            0xDB => {
                let mut p = 0;
                while p < seg.len() {
                    let pq = seg[p] >> 4;
                    let tq = (seg[p] & 3) as usize;
                    p += 1;
                    for &z in ZIGZAG.iter() {
                        let v = if pq == 0 {
                            let v = *seg.get(p).ok_or("jpeg: DQT")?;
                            p += 1;
                            u16::from(v)
                        } else {
                            let v = u16::from_be_bytes([
                                *seg.get(p).ok_or("jpeg: DQT")?,
                                *seg.get(p + 1).ok_or("jpeg: DQT")?,
                            ]);
                            p += 2;
                            v
                        };
                        qt[tq][z] = v;
                    }
                }
            }
            0xDD => {
                if seg.len() >= 2 {
                    restart_interval = u16::from_be_bytes([seg[0], seg[1]]) as usize;
                }
            }
            0xDA => {
                let n = seg.first().copied().unwrap_or(0) as usize;
                if n == 0 || n > 4 || seg.len() < 1 + 2 * n + 3 {
                    return Err("jpeg: SOS".into());
                }
                if !progressive && (n != comps.len() || comps.is_empty()) {
                    return Err("jpeg: only a single interleaved scan is supported".into());
                }
                let mut in_scan = Vec::with_capacity(n);
                for k in 0..n {
                    let id = seg[1 + 2 * k];
                    let t = seg[2 + 2 * k];
                    let ci = comps
                        .iter()
                        .position(|c| c.id == id)
                        .ok_or_else(|| "jpeg: SOS component".to_string())?;
                    comps[ci].td = (t >> 4) as usize & 3;
                    comps[ci].ta = (t & 15) as usize & 3;
                    in_scan.push(ci);
                }
                if !progressive {
                    sos = Some(i + 2 + len);
                    break;
                }
                // 프로그레시브: 이 스캔을 계수 버퍼에 쌓고 다음 마커로.
                let g = match geom {
                    Some(g) => g,
                    None => {
                        let g = geometry(&mut comps, w, h)?;
                        coefs = comps
                            .iter()
                            .map(|c| vec![0i16; g.mcus_x * c.h * g.mcus_y * c.v * 64])
                            .collect();
                        geom = Some(g);
                        g
                    }
                };
                let sc = Scan {
                    comps: in_scan,
                    ss: seg[1 + 2 * n] as usize,
                    se: seg[2 + 2 * n] as usize,
                    ah: u32::from(seg[3 + 2 * n] >> 4),
                    al: u32::from(seg[3 + 2 * n] & 15),
                };
                // DC 스캔 = 자리 0 만 · AC 스캔 = 성분 하나 · 띠 1~63 · 비트 자리 0~13.
                let ok = sc.al <= 13
                    && sc.ah <= 13
                    && if sc.ss == 0 {
                        sc.se == 0
                    } else {
                        n == 1 && sc.ss <= sc.se && sc.se <= 63
                    };
                if !ok {
                    return Err("jpeg: progressive scan parameters".into());
                }
                i = prog_scan(
                    b,
                    i + 2 + len,
                    &sc,
                    &comps,
                    &g,
                    (w, h),
                    (&dc, &ac),
                    restart_interval,
                    &mut coefs,
                )?;
                scans += 1;
                continue;
            }
            _ => {}
        }
        i += 2 + len;
    }
    if sos.is_none() && scans == 0 {
        return Err("jpeg: no scan (SOS)".into());
    }
    let Geom {
        hmax,
        vmax,
        mcus_x,
        mcus_y,
    } = match geom {
        Some(g) => g,
        None => geometry(&mut comps, w, h)?,
    };
    // 성분 평면(MCU 격자 크기).
    let mut planes: Vec<Vec<u8>> = comps
        .iter()
        .map(|c| vec![0u8; mcus_x * c.h * 8 * mcus_y * c.v * 8])
        .collect();
    let plane_w: Vec<usize> = comps.iter().map(|c| mcus_x * c.h * 8).collect();
    let t = idct_table();
    let mut coef = [0f32; 64];
    let mut block = [0u8; 64];
    // 프로그레시브: 쌓인 계수를 역양자화 · IDCT 해 평면에(블록 격자 = MCU 격자 전체 · 안 채워진 블록은 0 = 회색).
    for (ci, c) in comps.iter().enumerate().filter(|_| progressive) {
        let q = &qt[c.tq];
        let (bw, bh) = (mcus_x * c.h, mcus_y * c.v);
        let pw = plane_w[ci];
        for (bi, blk) in coefs[ci].chunks_exact(64).take(bw * bh).enumerate() {
            for (k, &v) in blk.iter().enumerate() {
                let z = ZIGZAG[k];
                coef[z] = f32::from(v) * f32::from(q[z]);
            }
            idct8x8(&coef, &t, &mut block);
            let (px0, py0) = ((bi % bw) * 8, (bi / bw) * 8);
            for yy in 0..8 {
                let row = (py0 + yy) * pw + px0;
                planes[ci][row..row + 8].copy_from_slice(&block[yy * 8..yy * 8 + 8]);
            }
        }
    }
    drop(coefs);
    let mut br = Bits::new(b, sos.unwrap_or(b.len()));
    let mut preds = vec![0i32; comps.len()];
    let total_mcus = if progressive { 0 } else { mcus_x * mcus_y };
    for mcu in 0..total_mcus {
        if restart_interval > 0 && mcu > 0 && mcu % restart_interval == 0 {
            br.restart()?;
            preds.iter_mut().for_each(|p| *p = 0);
        }
        let (mx, my) = (mcu % mcus_x, mcu / mcus_x);
        for (ci, c) in comps.iter().enumerate() {
            let q = &qt[c.tq];
            for by in 0..c.v {
                for bx in 0..c.h {
                    coef.iter_mut().for_each(|v| *v = 0.0);
                    // DC.
                    let s = br.decode(&dc[c.td])? as u32;
                    if s > 16 {
                        return Err("jpeg: DC size".into());
                    }
                    let diff = br.receive_extend(s);
                    preds[ci] = preds[ci].wrapping_add(diff);
                    coef[0] = preds[ci].wrapping_mul(i32::from(q[0])) as f32;
                    // AC.
                    let mut k = 1usize;
                    while k < 64 {
                        let rs = br.decode(&ac[c.ta])?;
                        let r = (rs >> 4) as usize;
                        let s = (rs & 15) as u32;
                        if s == 0 {
                            if r == 15 {
                                k += 16;
                                continue;
                            }
                            break; // EOB
                        }
                        k += r;
                        if k > 63 {
                            return Err("jpeg: AC run past block".into());
                        }
                        let z = ZIGZAG[k];
                        coef[z] = (br.receive_extend(s) * i32::from(q[z])) as f32;
                        k += 1;
                    }
                    idct8x8(&coef, &t, &mut block);
                    // 평면에 쓰기.
                    let px0 = (mx * c.h + bx) * 8;
                    let py0 = (my * c.v + by) * 8;
                    let pw = plane_w[ci];
                    let plane = &mut planes[ci];
                    for yy in 0..8 {
                        let row = (py0 + yy) * pw + px0;
                        plane[row..row + 8].copy_from_slice(&block[yy * 8..yy * 8 + 8]);
                    }
                }
            }
        }
    }
    // 성분 평면 → RGBA(최근접 업샘플 · YCbCr → RGB).
    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
    let samp = |ci: usize, x: usize, y: usize| -> f32 {
        let c = &comps[ci];
        let sx = x * c.h / hmax;
        let sy = y * c.v / vmax;
        f32::from(planes[ci][sy * plane_w[ci] + sx])
    };
    for y in 0..h as usize {
        for x in 0..w as usize {
            if comps.len() == 1 {
                let g = samp(0, x, y) as u8;
                rgba.extend_from_slice(&[g, g, g, 255]);
            } else {
                let yy = samp(0, x, y);
                let cb = samp(1, x, y) - 128.0;
                let cr = samp(2, x, y) - 128.0;
                let r = yy + 1.402 * cr;
                let g = yy - 0.344_136 * cb - 0.714_136 * cr;
                let bl = yy + 1.772 * cb;
                rgba.extend_from_slice(&[
                    r.round().clamp(0.0, 255.0) as u8,
                    g.round().clamp(0.0, 255.0) as u8,
                    bl.round().clamp(0.0, 255.0) as u8,
                    255,
                ]);
            }
        }
    }
    Ok(IconImage { w, h, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let s = s.trim();
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
            .collect()
    }

    fn px(img: &IconImage, x: u32, y: u32) -> [u8; 3] {
        let o = ((y * img.w + x) * 4) as usize;
        [img.rgba[o], img.rgba[o + 1], img.rgba[o + 2]]
    }

    fn near(a: [u8; 3], b: [u8; 3], tol: i32) -> bool {
        (0..3).all(|i| (i32::from(a[i]) - i32::from(b[i])).abs() <= tol)
    }

    #[test]
    fn baseline_420_color_quadrants_and_dimensions() {
        // sips로 만든 16×16 4분면(빨강·초록·파랑·흰색) · 4:2:0 · DRI 있음.
        let b = hex(include_str!("../tests/quad.hex"));
        assert_eq!(dimensions(&b), Some((16, 16)));
        let img = decode(&b, &|_, _| Ok(())).expect("decode");
        assert_eq!((img.w, img.h), (16, 16));
        // 4:2:0 크로마 경계에서 번지므로 각 분면의 안쪽 픽셀로 본다.
        assert!(
            near(px(&img, 2, 2), [255, 0, 0], 40),
            "{:?}",
            px(&img, 2, 2)
        );
        assert!(
            near(px(&img, 13, 2), [0, 255, 0], 40),
            "{:?}",
            px(&img, 13, 2)
        );
        assert!(
            near(px(&img, 2, 13), [0, 0, 255], 40),
            "{:?}",
            px(&img, 2, 13)
        );
        assert!(
            near(px(&img, 13, 13), [255, 255, 255], 20),
            "{:?}",
            px(&img, 13, 13)
        );
    }

    #[test]
    fn baseline_gray_gradient() {
        // 회색 16×16 · 값 = x*16 + y(품질 95).
        let b = hex(include_str!("../tests/gray.hex"));
        let img = decode(&b, &|_, _| Ok(())).expect("decode");
        for (x, y) in [(0u32, 0u32), (8, 8), (15, 15), (3, 12), (12, 3)] {
            let want = (x * 16 + y).min(255) as u8;
            let got = px(&img, x, y);
            assert_eq!(got[0], got[1]);
            assert!(
                (i32::from(got[0]) - i32::from(want)).abs() <= 6,
                "({x},{y}) got {} want {want}",
                got[0]
            );
        }
    }

    #[test]
    fn size_check_and_unsupported_kinds() {
        let b = hex(include_str!("../tests/quad.hex"));
        let e = decode(&b, &|w, h| Err(format!("too big {w}x{h}"))).expect_err("check");
        assert!(e.contains("too big 16x16"));
        // 기저 자료에 SOF2 표식만 붙인 것 = 스캔 머리가 프로그레시브 규칙에 안 맞는다 → 오류(패닉 0).
        let mut p = b.clone();
        let sof = p.windows(2).position(|w| w == [0xFF, 0xC0]).expect("SOF0");
        p[sof + 1] = 0xC2;
        let e = decode(&p, &|_, _| Ok(())).expect_err("progressive");
        assert!(e.contains("progressive scan"), "{e}");
        // 산술 부호(SOF9)는 여전히 미지원 안내.
        let mut a = b;
        a[sof + 1] = 0xC9;
        let e = decode(&a, &|_, _| Ok(())).expect_err("arithmetic");
        assert!(e.contains("arithmetic"), "{e}");
        assert!(decode(b"hello", &|_, _| Ok(())).is_err());
    }

    /// T-237 프로그레시브: 같은 그림을 같은 품질로 기저 · 프로그레시브로 저장한 쌍(Pillow · 양자화 계수가 같다)은 풀이 결과가
    /// **픽셀 단위로 같다** — 4:2:0 · 4:4:4 · 4:2:2 · 회색 · 재시작 간격(DRI) · 크기는 MCU 의 배수가 아님(비인터리브 스캔의 블록 격자).
    /// 스캔 = DC 첫/정제 · AC 첫/정제(연속 근사) · EOB 런이 섞인 표준 스크립트(색 10 · 회색 6).
    #[test]
    fn progressive_matches_baseline_pixel_for_pixel() {
        let pairs = [
            (
                "c420",
                include_str!("../tests/base_c420.hex"),
                include_str!("../tests/prog_c420.hex"),
                (45, 37),
            ),
            (
                "c444",
                include_str!("../tests/base_c444.hex"),
                include_str!("../tests/prog_c444.hex"),
                (33, 20),
            ),
            (
                "c422",
                include_str!("../tests/base_c422.hex"),
                include_str!("../tests/prog_c422.hex"),
                (40, 24),
            ),
            (
                "gray",
                include_str!("../tests/base_gray.hex"),
                include_str!("../tests/prog_gray.hex"),
                (29, 43),
            ),
            (
                "rst",
                include_str!("../tests/base_rst.hex"),
                include_str!("../tests/prog_rst.hex"),
                (45, 37),
            ),
        ];
        for (name, base, prog, dim) in pairs {
            let (base, prog) = (hex(base), hex(prog));
            assert!(prog.windows(2).any(|w| w == [0xFF, 0xC2]), "{name}: SOF2");
            assert!(
                prog.windows(2).filter(|w| *w == [0xFF, 0xDA]).count() > 1,
                "{name}: 스캔 여러 번"
            );
            assert_eq!(dimensions(&prog), Some(dim), "{name}");
            let a = decode(&base, &|_, _| Ok(())).expect("baseline");
            let b = decode(&prog, &|_, _| Ok(())).expect("progressive");
            assert_eq!((b.w, b.h), dim, "{name}");
            let diff = a.rgba.iter().zip(&b.rgba).filter(|(x, y)| x != y).count();
            assert_eq!(diff, 0, "{name}: 기저와 다른 바이트 {diff}");
        }
    }

    /// 깨진 프로그레시브 입력은 오류이거나 풀리되 패닉하지 않는다 — 어느 자리에서 잘라도 · 한 바이트를 뒤집어도.
    #[test]
    fn progressive_truncated_or_flipped_never_panics() {
        let prog = hex(include_str!("../tests/prog_c420.hex"));
        // 크기 바이트가 뒤집히면 거대한 그림이 된다 → 호출자 검사(미리보기의 픽셀 상한과 같은 자리)로 막는다.
        let small = |w: u32, h: u32| {
            if w > 256 || h > 256 {
                Err("too big".to_string())
            } else {
                Ok(())
            }
        };
        for cut in (2..prog.len()).step_by(7) {
            let _ = decode(&prog[..cut], &small);
        }
        for at in (2..prog.len()).step_by(3) {
            let mut p = prog.clone();
            p[at] ^= 0x5A;
            let _ = decode(&p, &small);
        }
    }

    /// 성분이 하나인 그림은 표본 비율(2×2 로 적는 인코더가 있다)과 무관하게 블록 하나가 MCU 다 → 1×1 과 같은 결과.
    #[test]
    fn single_component_ignores_sampling_factors() {
        let b = hex(include_str!("../tests/gray.hex"));
        let want = decode(&b, &|_, _| Ok(())).expect("decode");
        let mut p = b;
        let sof = p.windows(2).position(|w| w == [0xFF, 0xC0]).expect("SOF0");
        // SOF: FFC0 len(2) P(1) Y(2) X(2) Nf(1) [id, HV, Tq] → HV = sof + 11.
        assert_eq!(p[sof + 11], 0x11);
        p[sof + 11] = 0x22;
        let got = decode(&p, &|_, _| Ok(())).expect("decode 2x2");
        assert_eq!(got.rgba, want.rgba);
    }
}
