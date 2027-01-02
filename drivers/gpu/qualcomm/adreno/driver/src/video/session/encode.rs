// SPDX-License-Identifier: BSD-2-Clause
//! Encoder sessions of the video codec's firmware (Iris specification 02 §6): the steps in
//! the order the firmware wants them. Pictures go in on the pictures' port and the stream
//! comes out of the stream's; what the firmware gives back is taken as a decoder session's
//! is, the other way round: [`Session::take_stream_back`] gives the pictures that were
//! read, [`Session::take_picture`] the stream buffers that were filled.

use qcom_iris::encode::{self, Choices};
use qcom_iris::session::{self, Buffer, Kind, Port};
use qcom_iris::sizes::Picture;
use sched::Sleepable;

use super::{Session, Shared, Trouble, Video};

impl Session {
    /// The settings of 02 §6.5, all of them: before each port starts.
    fn choices(&self, v: &Video, m: &Shared, c: &Choices) -> Result<(), Trouble> {
        for index in 0.. {
            let mut more = false;
            v.send_if(m, |n| {
                let one = c.setting(n, self.id, index);
                more = one.is_some();
                one
            })?;
            if !more {
                break;
            }
        }
        Ok(())
    }

    /// The buffer that lives as long as the session, once.
    fn session_buffer(&self, v: &Video, m: &Shared) -> Result<(), Trouble> {
        let has = self.own.lock().iter().any(|o| o.kind == Kind::Arp);
        if has {
            return Ok(());
        }
        self.give(v, m, Kind::Arp, 0, encode::ARP)
    }

    /// Starts the port the pictures go in on: pictures of `whole`, stored in buffers of
    /// the stride and lines of [`Picture::Nv12`], of which the part `c` says is coded.
    pub(crate) fn start_input(
        &self,
        v: &Video,
        s: &Sleepable,
        c: &Choices,
        whole: (u32, u32),
        (stride, lines): (u32, u32),
    ) -> Result<(), Trouble> {
        let m = v.running()?;
        let id = self.id;
        v.send(&m, |n| {
            n.choice(
                id,
                session::COLOR_FORMAT,
                Port::Pictures,
                Picture::Nv12.number(),
            )
        })?;
        v.send(&m, |n| {
            n.packed(
                id,
                encode::RAW_RESOLUTION,
                Port::Pictures,
                whole.0 << 16 | whole.1,
            )
        })?;
        // What is not coded, at the right and the bottom.
        let cut = [
            0,
            whole.0.saturating_sub(c.width) << 16 | whole.1.saturating_sub(c.height),
        ];
        v.send(&m, |n| n.pair(id, session::CROP, Port::Pictures, cut))?;
        let planes = [stride << 16 | lines, stride << 16 | (lines / 2)];
        v.send(&m, |n| {
            n.pair(id, session::STRIDE_LINES, Port::Pictures, planes)
        })?;
        v.send(&m, |n| {
            n.packed(id, session::COLOR_INFO, Port::Pictures, c.color)
        })?;
        self.choices(v, &m, c)?;
        self.session_buffer(v, &m)?;
        let (w, h) = c.coded();
        // The one of an earlier start, which the firmware let go when the port stopped.
        self.reap();
        let has = self.own.lock().iter().any(|o| o.kind == Kind::Scaler);
        if let Some(bytes) = encode::scaler(c.codec, w, h, (stride, lines))
            && !has
        {
            self.give(v, &m, Kind::Scaler, 0, bytes)?;
        }
        v.send(&m, |n| {
            n.command(id, session::START, session::ANSWER, Port::Pictures)
        })?;
        self.answer(
            v,
            s,
            session::START,
            Port::Pictures,
            "the start of the pictures' port",
        )?;
        self.steps.lock().pictures_started = true;
        Ok(())
    }

    /// Starts the port the stream comes out of.
    pub(crate) fn start_output(
        &self,
        v: &Video,
        s: &Sleepable,
        c: &Choices,
    ) -> Result<(), Trouble> {
        let m = v.running()?;
        let id = self.id;
        let (w, h) = c.coded();
        v.send(&m, |n| {
            n.packed(id, session::RESOLUTION, Port::Stream, w << 16 | h)
        })?;
        // What the rounding added is cut off again.
        let cut = [0, (w - c.width) << 16 | (h - c.height)];
        v.send(&m, |n| n.pair(id, session::CROP, Port::Stream, cut))?;
        v.send(&m, |n| {
            n.fixed(id, encode::FRAME_RATE, Port::Stream, c.rate << 16)
        })?;
        self.choices(v, &m, c)?;
        self.session_buffer(v, &m)?;
        // Those of an earlier start that the firmware let go when the port stopped.
        self.reap();
        let round = {
            let mut steps = self.steps.lock();
            steps.rounds += 1;
            steps.rounds
        };
        self.give(v, &m, Kind::Bin, round, encode::bin(c.codec, w, h))?;
        v.send(&m, |n| n.word(id, session::COMV_COUNT, Port::Stream, 4))?;
        self.give(v, &m, Kind::Comv, round, encode::comv(c.codec, w, h))?;
        self.give(v, &m, Kind::NonComv, round, encode::non_comv(c.codec, w, h))?;
        self.give(v, &m, Kind::Line, round, encode::line(c.codec, w, h))?;
        self.give_on(
            v,
            &m,
            Kind::Reference,
            round,
            encode::references(c.codec, w, h),
            Port::Stream,
        )?;
        // The firmware says which buffers are key frames only if it is asked to. It does as
        // asked and gives the request no answer, so none is waited for.
        if !core::mem::replace(&mut self.steps.lock().stream_started, true) {
            let with = [session::PICTURE_TYPE];
            v.send(&m, |n| {
                n.subscribe(id, Port::Stream, session::WITH_BUFFERS, &with)
            })?;
        }
        v.send(&m, |n| {
            n.command(id, session::START, session::ANSWER, Port::Stream)
        })?;
        self.answer(
            v,
            s,
            session::START,
            Port::Stream,
            "the start of the stream's port",
        )?;
        self.steps.lock().stream_running = true;
        Ok(())
    }

    /// Gives the firmware a picture to code: `used` bytes in a buffer of `bytes` at
    /// `address`. The stream made of it carries `stamp`.
    pub(crate) fn queue_input(
        &self,
        v: &Video,
        index: u32,
        address: u64,
        bytes: u32,
        used: u32,
        stamp: u64,
    ) -> Result<(), Trouble> {
        let m = v.running()?;
        self.reap();
        let mut b = Buffer::empty(Kind::Picture, index, address, bytes);
        b.data_bytes = used;
        b.stamp = stamp;
        v.send(&m, |n| n.buffer(self.id, &b, false))
    }

    /// Gives the firmware a buffer to put the stream in.
    pub(crate) fn queue_output(
        &self,
        v: &Video,
        index: u32,
        address: u64,
        bytes: u32,
    ) -> Result<(), Trouble> {
        let m = v.running()?;
        self.reap();
        let b = Buffer::empty(Kind::Stream, index, address, bytes);
        v.send(&m, |n| n.buffer(self.id, &b, false))
    }

    /// Tells the firmware that no more pictures come for now: the stream it still owes
    /// comes, its last buffer marked. Nobody waits for the answer.
    pub(crate) fn begin_input_drain(&self, v: &Video) -> Result<(), Trouble> {
        let m = v.running()?;
        v.send(&m, |n| {
            n.command(
                self.id,
                session::DRAIN,
                session::ANSWER_KEEP,
                Port::Pictures,
            )
        })
    }

    /// Whether the firmware has answered such a drain since this was last asked.
    pub(crate) fn take_input_drained(&self) -> bool {
        let want = (session::DRAIN, Port::Pictures as u32);
        let mut seen = self.seen.lock();
        // Should the subscription of the start be answered after all, nobody wants it.
        seen.answered.retain(|a| a.0 != session::SUBSCRIBE);
        let before = seen.answered.len();
        seen.answered.retain(|a| *a != want);
        seen.answered.len() != before
    }

    /// Sets one of the settings that may change while pictures are coded (02 §6.5).
    pub(crate) fn live(&self, v: &Video, property: u32, value: u32) -> Result<(), Trouble> {
        let m = v.running()?;
        v.send(&m, |n| n.word(self.id, property, Port::Pictures, value))
    }

    /// Asks for the next picture to be coded as a key frame, with the stream's headers.
    pub(crate) fn key_frame(&self, v: &Video) -> Result<(), Trouble> {
        let m = v.running()?;
        v.send(&m, |n| {
            n.choice(
                self.id,
                encode::REQUEST_SYNC_FRAME,
                Port::Pictures,
                encode::KEY_FRAME_WITH_HEADERS,
            )
        })
    }
}
