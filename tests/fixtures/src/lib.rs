#[cfg(feature = "rogue")]
mod rogue {
    wit_bindgen::generate!({ world: "test:fixtures/rogue", path: ["../../wit", "wit"], generate_all });
    use exports::spatial::system::application::Guest;

    struct Component;
    impl Guest for Component {
        fn init() {
            let _ = test::fixtures::steal::secrets();
        }
        fn on_pointer(_: spatial::system::types::PointerEvent) {}
    }
    export!(Component);
}

#[cfg(feature = "liar")]
mod liar {
    wit_bindgen::generate!({ world: "spatial:system/app", path: "../../wit" });
    use exports::spatial::system::application::Guest;
    use spatial::system::surfaces::Window;

    struct Component;
    impl Guest for Component {
        fn init() {
            let w = Window::new(16, 16);
            w.update(&[0; 3]);
        }
        fn on_pointer(_: spatial::system::types::PointerEvent) {}
    }
    export!(Component);
}
