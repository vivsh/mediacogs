use super::capture;

#[tokio::test]
async fn capture_keeps_scratch_off_the_future_and_drains_after_the_limit() {
    let input = vec![0x41; 24 * 1024];
    let mut unread = input.as_slice();
    let future = capture(&mut unread, 3);

    // A pipe read must leave room for the futures that await it, including both reads in try_join!.
    assert!(std::mem::size_of_val(&future) < 8192);
    let (prefix, truncated) = future.await.unwrap();
    assert_eq!(prefix, b"AAA");
    assert!(truncated);
    assert!(unread.is_empty());
}
