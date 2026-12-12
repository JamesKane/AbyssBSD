// SPDX-License-Identifier: BSD-2-Clause
//! Tracing paths between pins and converters (`hdaa_audio_build_tree` and
//! the `hdaa_audio_trace_*` family).

use alloc::vec::Vec;

use super::model::{Bind, Dir, MAX_DEPTH, Nid, oss};
use super::{Config, model::Widget};
use crate::graph::WidgetKind;

/// Two widgets agree on everything a converter pair must (`memcmp` of
/// `w->param`).
fn same_params(a: &Widget, b: &Widget) -> bool {
    a.caps == b.caps
        && a.out_amp_cap == b.out_amp_cap
        && a.in_amp_cap == b.in_amp_cap
        && a.stream_formats == b.stream_formats
        && a.pcm_size_rate == b.pcm_size_rate
        && a.eapd == b.eapd
}

impl Config {
    /// `hdaa_audio_build_tree`.
    pub(crate) fn build_tree(&mut self) {
        for j in 0..self.assocs.len() {
            if !self.assocs[j].enabled {
                continue;
            }
            let ok = if self.assocs[j].dir == Dir::Out {
                loop {
                    let ok = self.trace_as_out(j, 0);
                    if !ok && self.assocs[j].hp_redir.is_some() && !self.assocs[j].fake_redir {
                        // The codec cannot redirect headphones in analog;
                        // try again with one more converter.
                        self.assocs[j].fake_redir = true;
                        continue;
                    }
                    break ok;
                }
            } else if self.assocs[j].mixed {
                self.trace_as_in(j)
            } else {
                self.trace_as_in_mch(j, 0)
            };
            if !ok {
                self.assocs[j].enabled = false;
            }
        }
        for j in 0..self.assocs.len() {
            if self.assocs[j].enabled {
                self.adddac(j);
            }
        }
        self.trace_as_extra();
    }

    /// `hdaa_audio_trace_dac`: the smallest converter at or above `min`
    /// reachable from `nid`, or 0. With `only` set, marks the path to that
    /// converter for pin sequence `seq` of association `a`.
    #[allow(clippy::too_many_arguments, reason = "the C function's signature")]
    pub(crate) fn trace_dac(
        &mut self,
        a: usize,
        seq: usize,
        nid: Nid,
        dupseq: Option<usize>,
        min: u16,
        only: Nid,
        depth: u32,
    ) -> Nid {
        if !self.spend() {
            return 0;
        }
        if depth > MAX_DEPTH {
            return 0;
        }
        let Some(wi) = self.index_of(nid) else {
            return 0;
        };
        {
            let w = &self.widgets[wi];
            if !w.enabled {
                return 0;
            }
            // Use only unused widgets.
            if w.bind.assoc().is_some_and(|b| b != a) {
                return 0;
            }
            match dupseq {
                None if w.seq_mask != 0 => return 0,
                // If this is headphones, allow the duplicate first pin.
                Some(d) if w.seq_mask != 0 && w.seq_mask & (1 << d) == 0 => return 0,
                _ => {}
            }
        }
        let kind = self.widgets[wi].kind;
        let mut m: Nid = 0;
        let mut im: Option<usize> = None;
        match kind {
            // Do not traverse an input.
            WidgetKind::Input => {}
            WidgetKind::Output => {
                // Tracing headphones takes the converter of the first pin.
                let dup_ok = dupseq.is_none_or(|d| self.assocs[a].dacs[0][d] == nid);
                if (only == 0 || only == nid) && u16::from(nid) >= min && dup_ok {
                    m = nid;
                }
            }
            WidgetKind::Pin if depth > 0 => {}
            _ => {
                // The reachable converter with the smallest node number
                // that respects the constraints.
                for i in 0..self.widgets[wi].conns.len() {
                    let c = self.widgets[wi].conns[i];
                    if !c.enabled {
                        continue;
                    }
                    if self.widgets[wi].selected.is_some_and(|s| s != i) {
                        continue;
                    }
                    let ret = self.trace_dac(a, seq, c.nid, dupseq, min, only, depth + 1);
                    if ret != 0 {
                        if m == 0 || ret < m {
                            m = ret;
                            im = Some(i);
                        }
                        if only != 0 || dupseq.is_some() {
                            break;
                        }
                    }
                }
                let w = &mut self.widgets[wi];
                if im.is_some()
                    && only != 0
                    && ((w.conns.len() > 1 && w.kind != WidgetKind::Mixer)
                        || w.kind == WidgetKind::Selector)
                {
                    w.selected = im;
                }
            }
        }
        if m != 0 && only != 0 {
            let w = &mut self.widgets[wi];
            w.bind = Bind::Assoc(a);
            w.seq_mask |= 1 << seq;
        }
        m
    }

    /// `hdaa_audio_trace_adc`: like `trace_dac`, but from a pin toward
    /// converters that take input, walking the connections backwards.
    #[allow(clippy::too_many_arguments, reason = "the C function's signature")]
    pub(crate) fn trace_adc(
        &mut self,
        a: usize,
        seq: usize,
        nid: Nid,
        mixed: bool,
        min: u16,
        only: Nid,
        depth: u32,
        length: &mut i32,
        onlylength: i32,
    ) -> Nid {
        if !self.spend() {
            return 0;
        }
        if depth > MAX_DEPTH {
            return 0;
        }
        let Some(wi) = self.index_of(nid) else {
            return 0;
        };
        {
            let w = &self.widgets[wi];
            if !w.enabled {
                return 0;
            }
            if w.bind.assoc().is_some_and(|b| b != a) {
                return 0;
            }
            if !mixed && w.seq_mask != 0 {
                return 0;
            }
        }
        let kind = self.widgets[wi].kind;
        let mut m: Nid = 0;
        let mut lm = MAX_DEPTH as i32;
        match kind {
            WidgetKind::Input => {
                let d = depth as i32;
                if (only == 0 || only == nid)
                    && u16::from(nid) >= min
                    && (onlylength == 0 || onlylength == d)
                {
                    m = nid;
                    *length = d;
                }
            }
            WidgetKind::Pin if depth > 0 => {}
            _ => {
                // Find reachable converters, trying each widget that takes
                // this one as an input.
                for j in 0..self.widgets.len() {
                    if !self.widgets[j].enabled {
                        continue;
                    }
                    let mut im: Option<usize> = None;
                    for i in 0..self.widgets[j].conns.len() {
                        let c = self.widgets[j].conns[i];
                        if !c.enabled || c.nid != nid {
                            continue;
                        }
                        let jn = self.widgets[j].nid;
                        let ret = self.trace_adc(
                            a,
                            seq,
                            jn,
                            mixed,
                            min,
                            only,
                            depth + 1,
                            length,
                            onlylength,
                        );
                        if ret != 0 {
                            if m == 0 || ret < m || (ret == m && *length < lm) {
                                m = ret;
                                im = Some(i);
                                lm = *length;
                            } else {
                                *length = lm;
                            }
                            if only != 0 {
                                break;
                            }
                        }
                    }
                    let wc = &mut self.widgets[j];
                    if im.is_some()
                        && only != 0
                        && ((wc.conns.len() > 1 && wc.kind != WidgetKind::Mixer)
                            || wc.kind == WidgetKind::Selector)
                    {
                        wc.selected = im;
                    }
                }
            }
        }
        if m != 0 && only != 0 {
            let w = &mut self.widgets[wi];
            w.bind = Bind::Assoc(a);
            w.seq_mask |= 1 << seq;
        }
        m
    }

    /// `hdaa_audio_undo_trace`: erases a trace of association `a`, of one
    /// pin sequence number or (`None`) all.
    pub(crate) fn undo_trace(&mut self, a: usize, seq: Option<usize>) {
        for w in &mut self.widgets {
            if !w.enabled || w.bind != Bind::Assoc(a) {
                continue;
            }
            if let Some(s) = seq {
                w.seq_mask &= !(1 << s);
                if w.seq_mask == 0 {
                    w.bind = Bind::Unbound;
                    w.selected = None;
                }
            } else {
                w.bind = Bind::Unbound;
                w.seq_mask = 0;
                w.selected = None;
            }
        }
    }

    /// `hdaa_audio_trace_as_out`: converters for the pins of an output
    /// association from sequence `seq` on, backing up to try the next
    /// converter when a later pin fails.
    pub(crate) fn trace_as_out(&mut self, a: usize, seq: usize) -> bool {
        let Some(i) = (seq..16).find(|&i| self.assocs[a].pins[i] != 0) else {
            return true;
        };
        let hpredir = if i == 15 && !self.assocs[a].fake_redir {
            self.assocs[a].hp_redir
        } else {
            None
        };
        let pin = self.assocs[a].pins[i];
        let mut min = 0u16;
        loop {
            let res = self.trace_dac(a, i, pin, hpredir, min, 0, 0);
            if res == 0 {
                return false;
            }
            // Trace again to mark the path.
            self.trace_dac(a, i, pin, hpredir, min, res, 0);
            self.assocs[a].dacs[0][i] = res;
            if self.trace_as_out(a, i + 1) {
                return true;
            }
            self.undo_trace(a, Some(i));
            self.assocs[a].dacs[0][i] = 0;
            min = u16::from(res) + 1;
        }
    }

    /// `hdaa_audio_trace_as_in`: one converter that reaches every pin of a
    /// mixed input association.
    pub(crate) fn trace_as_in(&mut self, a: usize) -> bool {
        for j in 0..self.widgets.len() {
            let w = &self.widgets[j];
            if !w.enabled || w.kind != WidgetKind::Input {
                continue;
            }
            if w.bind.assoc().is_some_and(|b| b != a) {
                continue;
            }
            let adc = w.nid;
            let mut all = true;
            for i in 0..16 {
                let pin = self.assocs[a].pins[i];
                if pin == 0 {
                    continue;
                }
                let mut length = 0;
                if self.trace_adc(a, i, pin, true, 0, adc, 0, &mut length, 0) == 0 {
                    self.undo_trace(a, None);
                    self.assocs[a].dacs[0] = [0; 16];
                    all = false;
                    break;
                }
                self.assocs[a].dacs[0][i] = adc;
            }
            if all {
                return true;
            }
        }
        false
    }

    /// `hdaa_audio_trace_as_in_mch`: a converter for each pin of a
    /// multichannel input association.
    pub(crate) fn trace_as_in_mch(&mut self, a: usize, seq: usize) -> bool {
        let Some(i) = (seq..16).find(|&i| self.assocs[a].pins[i] != 0) else {
            return true;
        };
        let pin = self.assocs[a].pins[i];
        let mut min = 0u16;
        loop {
            let mut length = 0;
            let res = self.trace_adc(a, i, pin, false, min, 0, 0, &mut length, 0);
            if res == 0 {
                return false;
            }
            let only_length = length;
            self.trace_adc(a, i, pin, false, min, res, 0, &mut length, only_length);
            self.assocs[a].dacs[0][i] = res;
            if self.trace_as_in_mch(a, i + 1) {
                return true;
            }
            self.undo_trace(a, Some(i));
            self.assocs[a].dacs[0][i] = 0;
            min = u16::from(res) + 1;
        }
    }

    /// `hdaa_audio_dacs_equal`.
    fn dacs_equal(&self, w1: usize, w2: usize) -> bool {
        let (a, b) = (&self.widgets[w1], &self.widgets[w2]);
        if !same_params(a, b) {
            return false;
        }
        for w3 in &self.widgets {
            if !w3.enabled || w3.bind != a.bind || w3.conns.is_empty() {
                continue;
            }
            let (mut c1, mut c2) = (None, None);
            for (j, c) in w3.conns.iter().enumerate() {
                if !c.enabled {
                    continue;
                }
                if c.nid == a.nid {
                    c1 = Some(j);
                }
                if c.nid == b.nid {
                    c2 = Some(j);
                }
            }
            if c1.is_none() {
                continue;
            }
            if c2.is_none() || w3.kind != WidgetKind::Mixer {
                return false;
            }
        }
        true
    }

    /// `hdaa_audio_adcs_equal`.
    fn adcs_equal(&self, w1: usize, w2: usize) -> bool {
        let (a, b) = (&self.widgets[w1], &self.widgets[w2]);
        if !same_params(a, b) || a.conns.len() != 1 || b.conns.len() != 1 {
            return false;
        }
        if a.conns[0].nid == b.conns[0].nid {
            return true;
        }
        let (Some(w3), Some(w4)) = (self.widget(a.conns[0].nid), self.widget(b.conns[0].nid))
        else {
            return false;
        };
        if !w3.enabled || !w4.enabled {
            return false;
        }
        if w3.bind == w4.bind && w3.seq_mask == w4.seq_mask {
            return true;
        }
        if w4.bind.assoc().is_some() || w3.kind != w4.kind || !same_params(w3, w4) {
            return false;
        }
        w3.conns.len() == w4.conns.len()
            && w3.conns.iter().zip(&w4.conns).all(|(x, y)| x.nid == y.nid)
    }

    /// `hdaa_audio_adddac`: a second converter of the same kind that does
    /// the same job, to carry the second channel pair.
    pub(crate) fn adddac(&mut self, a: usize) {
        let mut pos: Option<usize> = None;
        for i in 0..16 {
            let d = self.assocs[a].dacs[0][i];
            if d == 0 {
                continue;
            }
            if pos.is_some_and(|p| d != self.assocs[a].dacs[0][p]) {
                return;
            }
            pos = Some(i);
        }
        let Some(pos) = pos else { return };
        let Some(w1) = self.index_of(self.assocs[a].dacs[0][pos]) else {
            return;
        };
        let w1_kind = self.widgets[w1].kind;
        let mut found = None;
        for w2 in 0..self.widgets.len() {
            let w = &self.widgets[w2];
            if !w.enabled || w.bind.assoc().is_some() {
                continue;
            }
            let ok = if w1_kind == WidgetKind::Output {
                w.kind == WidgetKind::Output && self.dacs_equal(w1, w2)
            } else {
                w.kind == WidgetKind::Input && self.adcs_equal(w1, w2)
            };
            if ok {
                found = Some(w2);
                break;
            }
        }
        let Some(w2) = found else { return };
        let (bind, mask) = (self.widgets[w1].bind, self.widgets[w1].seq_mask);
        self.widgets[w2].bind = bind;
        self.widgets[w2].seq_mask = mask;
        if w1_kind == WidgetKind::Input {
            let p1 = self.widgets[w1].conns[0].nid;
            let p2 = self.widgets[w2].conns[0].nid;
            if let (Some(i1), Some(i2)) = (self.index_of(p1), self.index_of(p2)) {
                let (bind, mask) = (self.widgets[i1].bind, self.widgets[i1].seq_mask);
                self.widgets[i2].bind = bind;
                self.widgets[i2].seq_mask = mask;
            }
        }
        let nid2 = self.widgets[w2].nid;
        let n = self.assocs[a].num_chans;
        if n >= 2 {
            return;
        }
        for i in 0..16 {
            if self.assocs[a].dacs[0][i] != 0 {
                self.assocs[a].dacs[n][i] = nid2;
            }
        }
        self.assocs[a].num_chans += 1;
    }

    /// `hdaa_audio_trace_to_out`: whether signal from `nid` reaches an
    /// output association (the input monitor and beep paths).
    fn trace_to_out(&mut self, nid: Nid, depth: u32) -> bool {
        if !self.spend() {
            return false;
        }
        if depth > MAX_DEPTH {
            return false;
        }
        let Some(wi) = self.index_of(nid) else {
            return false;
        };
        if !self.widgets[wi].enabled {
            return false;
        }
        // Use only unused widgets.
        if depth > 0 && self.widgets[wi].bind != Bind::Unbound {
            match self.widgets[wi].bind {
                Bind::Assoc(b) if self.assocs[b].dir == Dir::In => return false,
                Bind::Assoc(_) => {
                    self.widgets[wi].adc_monitor = true;
                    return true;
                }
                _ => return true,
            }
        }
        let mut res = false;
        match self.widgets[wi].kind {
            WidgetKind::Input => {}
            WidgetKind::Pin if depth > 0 => {}
            _ => {
                for j in 0..self.widgets.len() {
                    if !self.widgets[j].enabled {
                        continue;
                    }
                    for i in 0..self.widgets[j].conns.len() {
                        let c = self.widgets[j].conns[i];
                        if !c.enabled || c.nid != nid {
                            continue;
                        }
                        let jn = self.widgets[j].nid;
                        if self.trace_to_out(jn, depth + 1) {
                            res = true;
                            let wc = &mut self.widgets[j];
                            if wc.kind == WidgetKind::Selector && wc.selected.is_none() {
                                wc.selected = Some(i);
                            }
                        }
                    }
                }
            }
        }
        if res && self.widgets[wi].bind == Bind::Unbound {
            self.widgets[wi].bind = Bind::Any;
        }
        res
    }

    /// `hdaa_audio_trace_as_extra`: the input monitor and the beeper.
    fn trace_as_extra(&mut self) {
        let in_assoc =
            |c: &Self, w: &Widget| w.bind.assoc().is_some_and(|b| c.assocs[b].dir == Dir::In);
        for j in 0..self.widgets.len() {
            let w = &self.widgets[j];
            if !w.enabled || w.kind != WidgetKind::Mixer || !in_assoc(self, w) {
                continue;
            }
            let nid = w.nid;
            if self.trace_to_out(nid, 0) {
                self.widgets[j].oss_dev = Some(oss::IMIX);
            }
        }
        for j in 0..self.widgets.len() {
            let w = &self.widgets[j];
            if !w.enabled || w.kind != WidgetKind::Pin || !in_assoc(self, w) {
                continue;
            }
            let nid = w.nid;
            self.trace_to_out(nid, 0);
        }
        for j in 0..self.widgets.len() {
            let w = &self.widgets[j];
            if !w.enabled || w.kind != WidgetKind::BeepGenerator {
                continue;
            }
            let nid = w.nid;
            self.trace_to_out(nid, 0);
            self.widgets[j].bind = Bind::Any;
        }
    }
}

/// The path for [`Config::path`].
pub(crate) fn path(c: &Config, a: usize, seq: usize) -> Vec<Nid> {
    let Some(assoc) = c.assocs.get(a) else {
        return Vec::new();
    };
    let pin = *assoc.pins.get(seq).unwrap_or(&0);
    let conv = *assoc.dacs[0].get(seq).unwrap_or(&0);
    if pin == 0 || conv == 0 {
        return Vec::new();
    }
    let (from, to) = if assoc.dir == Dir::Out {
        (pin, conv)
    } else {
        (conv, pin)
    };
    let mut out = Vec::new();
    if !walk(c, a, seq, from, to, 0, &mut out) {
        return Vec::new();
    }
    if assoc.dir == Dir::In {
        out.reverse();
    }
    out
}

fn walk(
    c: &Config,
    a: usize,
    seq: usize,
    nid: Nid,
    to: Nid,
    depth: u32,
    out: &mut Vec<Nid>,
) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let Some(w) = c.widget(nid) else { return false };
    out.push(nid);
    if nid == to {
        return true;
    }
    for (i, conn) in w.conns.iter().enumerate() {
        if !conn.enabled
            || w.selected
                .is_some_and(|s| s != i && w.kind != WidgetKind::Mixer)
        {
            continue;
        }
        let Some(child) = c.widget(conn.nid) else {
            continue;
        };
        if !child.enabled || child.bind != Bind::Assoc(a) || child.seq_mask & (1 << seq) == 0 {
            continue;
        }
        if walk(c, a, seq, conn.nid, to, depth + 1, out) {
            return true;
        }
    }
    out.pop();
    false
}
