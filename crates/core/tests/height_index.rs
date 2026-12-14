use diffz_core::height_index::HeightIndex;
#[test]
fn prefix_updates_and_lookup() {
    let mut h = HeightIndex::new(5, 20.0);
    assert_eq!(h.total(), 100.0);
    h.update(1, 100.0).unwrap();
    assert_eq!(h.prefix(2), 120.0);
    assert_eq!(h.total(), 180.0);
    assert_eq!(h.locate(21.0), (1, 1.0));
    assert_eq!(h.locate(150.0), (3, 10.0));
}
#[test]
fn invalid_geometry_is_rejected() {
    let mut h = HeightIndex::new(2, 20.0);
    assert!(h.update(0, f32::NAN).is_err());
    assert!(h.update(4, 20.0).is_err());
    assert!(h.update(0, -1.0).is_err());
}
#[test]
fn empty_list_has_no_fake_row() {
    let h = HeightIndex::new(0, 20.0);
    assert_eq!(h.total(), 0.0);
    assert_eq!(h.locate(9.0), (0, 0.0));
}

#[test]
fn sparse_pages_match_dense_geometry_after_repeated_updates() {
    for n in [1, 127, 128, 129, 256, 513, 16_385] {
        let mut index = HeightIndex::new(n, 21.5);
        let mut dense = vec![21.5; n];
        for i in [n - 1, 0, 126, 127, 128, 129, 255, 256, n / 2, 127, n - 1] {
            if i >= n {
                continue;
            }
            let height = if dense[i] == 21.5 { 45.25 } else { 21.5 };
            dense[i] = height;
            index.update(i, height).unwrap();
        }
        let mut sum = 0.;
        for (i, &height) in dense.iter().enumerate() {
            assert_eq!(index.prefix(i), sum);
            assert_eq!(index.locate(sum), (i, 0.));
            assert_eq!(index.locate(sum + height - 0.25), (i, height - 0.25));
            sum += height;
        }
        assert_eq!(index.total(), sum);
        assert_eq!(index.locate(sum + 1.), (n - 1, dense[n - 1]));
        assert_eq!(index.locate(f32::NAN), (0, 0.));
    }
}
