use bmaptool_win::Plan;
use sha2::{Digest, Sha256};
use std::io::Cursor;
fn map(ranges: &str) -> String {
    let zeros = "0".repeat(64);
    let xml = format!(
        "<bmap version=\"2.0\">\r\n<ImageSize>10</ImageSize><BlockSize>4</BlockSize><BlocksCount>3</BlocksCount><MappedBlocksCount>2</MappedBlocksCount><ChecksumType>sha256</ChecksumType><BmapFileChecksum> {zeros} </BmapFileChecksum><BlockMap>{ranges}</BlockMap></bmap>"
    );
    xml.replace(&zeros, &format!("{:x}", Sha256::digest(xml.as_bytes())))
}
fn range(n: u64, bytes: &[u8]) -> String {
    format!("<Range chksum=\"{:x}\">{n}</Range>", Sha256::digest(bytes))
}
#[test]
fn mapped_zero_and_partial_tail_leave_gap_untouched() {
    let xml = map(&(range(0, &[0; 4]) + &range(2, &[8, 9])));
    let plan = Plan::parse(xml.as_bytes(), 10).unwrap();
    let mut input = Cursor::new([0, 0, 0, 0, 4, 5, 6, 7, 8, 9]);
    let mut out = Cursor::new([255; 10]);
    let mut verified = plan.preflight(&mut input).unwrap();
    verified.copy(&mut input, &mut out, |_| {}).unwrap();
    assert_eq!(*out.get_ref(), [0, 0, 0, 0, 255, 255, 255, 255, 8, 9]);
    verified.verify(&mut out, |_| {}).unwrap();
    out.get_mut()[9] = 0;
    assert_eq!(verified.verify(&mut out, |_| {}).unwrap_err().0, 6);
}
#[test]
fn invalid_input() {
    let xml = map(&(range(0, &[0; 4]) + &range(2, &[8, 9])));
    assert!(Plan::parse(xml.as_bytes(), 9).is_err());
    assert!(
        Plan::parse(
            map(&(range(0, &[0; 4]) + &range(0, &[0; 4]))).as_bytes(),
            10
        )
        .is_err()
    );
    assert!(Plan::parse(format!("<!DOCTYPE bmap>{xml}").as_bytes(), 10).is_err());
    assert_eq!(
        Plan::parse(format!("{xml} ").as_bytes(), 10).unwrap_err().0,
        3
    );
    let plan = Plan::parse(xml.as_bytes(), 10).unwrap();
    assert_eq!(
        plan.preflight(&mut Cursor::new([1; 10])).err().unwrap().0,
        3
    );
}
#[test]
fn full_copy_and_short_io() {
    let plan = Plan::full(10).unwrap();
    assert_eq!(plan.preflight(&mut Cursor::new([1; 9])).err().unwrap().0, 5);
    let mut src = Cursor::new([1; 10]);
    let mut copy = plan.preflight(&mut src).unwrap();
    let mut dst = Cursor::new(Vec::new());
    copy.copy(&mut src, &mut dst, |_| {}).unwrap();
    copy.verify(&mut dst, |_| {}).unwrap();
    assert_eq!(dst.into_inner(), vec![1; 10]);
}

#[test]
fn check_all_reports_every_mismatched_range() {
    let xml = map(&(range(0, &[0; 4]) + &range(2, &[8, 9])));
    let plan = Plan::parse(xml.as_bytes(), 10).unwrap();
    let ok = [0, 0, 0, 0, 4, 5, 6, 7, 8, 9];
    assert!(
        plan.check_all(&mut Cursor::new(ok), |_| Ok(()))
            .unwrap()
            .is_empty()
    );
    let mut both = ok;
    both[1] = 1;
    both[9] = 0;
    assert_eq!(
        plan.check_all(&mut Cursor::new(both), |_| Ok(())).unwrap(),
        vec![0, 1]
    );
    let mut unmapped = ok;
    unmapped[5] = 0xFF; // outside the map: not checked, not written
    assert!(
        plan.check_all(&mut Cursor::new(unmapped), |_| Ok(()))
            .unwrap()
            .is_empty()
    );
}
#[test]
fn declared_size_is_readable_for_preview() {
    let xml = map(&(range(0, &[0; 4]) + &range(2, &[8, 9])));
    assert_eq!(bmaptool_win::bmap_image_size(xml.as_bytes()).unwrap(), 10);
}
