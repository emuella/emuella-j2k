//! Requests that have a chance of being read.

use super::jpip::Input;

/// A field, and values that are near to good ones.
const FIELDS: &[&str] = &[
    "target=a",
    "target=b%20c",
    "tid=0",
    "tid=a.1",
    "cid=k1",
    "cid=k2",
    "cnew=http",
    "cnew=http-udp,http,http-tcp",
    "cclose=*",
    "cclose=k1,k2",
    "qid=1",
    "qid=7",
    "fsiz=23,17",
    "fsiz=12,9,closest",
    "fsiz=400,1,round-up",
    "roff=3,5",
    "rsiz=9,8",
    "comps=0,2-",
    "stream=0-0",
    "stream=0-3:2",
    "layers=1",
    "metareq=[xml_;asoc:83]!!",
    "metareq=[*:7]R0,[uuid/gs]",
    "len=100",
    "len=9",
    "quality=70",
    "align=yes",
    "wait=no",
    "wait=yes",
    "twait=5",
    "type=jpp-stream",
    "type=jpt-stream,raw",
    "type=jpp-stream;ptype=ext",
    "model=P*:L1,M0:37,H*,Hm",
    "model=-P3,P0:9",
    "model=t*c0r1p*:L2,-Hm",
    "tpmodel=0.1,-1.0-2.3",
    "need=t0-1c*r0,M*",
    "tpneed=0.0-3.2",
    "mset=0",
    "cap=depth:9,vc.a:4",
    "cap=config:3",
    "pref=progressive/r",
    "pref=color-meth:2",
    "srate=3",
    "roi=roof",
    "csf=1",
    "handled",
    "upload=raw",
    "subtarget=0-9",
];

/// Raw text, or fields that are put together and then spoilt.
pub fn text(input: &mut Input<'_>) -> String {
    let fields = input.byte() % 16;
    let mut text = Vec::new();
    for _ in 0..fields {
        if !text.is_empty() {
            text.push(b'&');
        }
        text.extend(input.one_of(FIELDS).as_bytes());
    }
    if fields == 0 {
        text.extend(input.take(1 << 12));
    } else {
        input.spoil(&mut text);
    }
    String::from_utf8_lossy(&text).into_owned()
}
