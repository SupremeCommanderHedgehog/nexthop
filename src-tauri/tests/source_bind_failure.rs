// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! A source that cannot bind is fatal: the headless relay must exit with
//! code 1 (see COMPATIBILITY.md) so a process supervisor notices.

mod common;

use common::*;
use std::time::{Duration, Instant};

#[test]
fn source_port_in_use_exits_with_code_1() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = taken.local_addr().unwrap().port();
    let config_path = temp_config_path("bind-failure");
    write_config(
        &config_path,
        &ConfigSpec::new(
            EndpointSpec::tcp_server(port),
            vec![DestSpec::from_endpoint(EndpointSpec::udp_client(
                ephemeral_udp_port(),
            ))],
        ),
    );
    let mut guard = ChildGuard {
        child: Some(spawn_relay(&config_path)),
        config: config_path,
    };

    let child = guard.child.as_mut().unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        assert!(Instant::now() < deadline, "relay kept running");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(1));
}
