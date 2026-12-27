// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026-present Patrick S Connallon

//! Several inputs in one config: each feeds only its own outputs, and one
//! that fails or is switched off leaves the others alone.

mod common;

use common::*;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::Path;
use std::process::ExitStatus;
use std::time::{Duration, Instant};

/// An input on `port` that sends to `dest` over UDP.
fn route(name: &str, enabled: bool, protocol: &str, port: u16, dest: u16) -> String {
    format!(
        "[[routes]]\nenabled = {enabled}\n\
         [routes.source]\nname = \"{name}\"\nprotocol = \"{protocol}\"\n\
         mode = \"server\"\naddress = \"127.0.0.1:{port}\"\n\
         [[routes.destinations]]\nprotocol = \"udp\"\nmode = \"client\"\n\
         address = \"127.0.0.1:{dest}\"\n"
    )
}

fn start(label: &str, health_port: Option<u16>, routes: &[String]) -> ChildGuard {
    let health = health_port.map_or(String::new(), |p| {
        format!("health_port = {p}\nhealth_bind_addr = \"127.0.0.1\"\n")
    });
    let config = temp_config_path(label);
    std::fs::write(&config, format!("[general]\n{health}\n{}", routes.concat())).unwrap();
    ChildGuard {
        child: Some(spawn_relay(&config)),
        config,
    }
}

fn receiver() -> (UdpSocket, u16) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let port = socket.local_addr().unwrap().port();
    (socket, port)
}

fn assert_nothing_arrives(socket: &UdpSocket, label: &str) {
    socket
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    assert_eq!(udp_try_recv(socket, label), None);
}

fn get(port: u16, path: &str) -> String {
    let mut stream = connect_tcp_when_ready(port);
    write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

fn wait_for_exit(guard: &mut ChildGuard) -> (ExitStatus, String) {
    let mut child = guard.child.take().unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("relay kept running");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().unwrap();
    let text = [out.stdout, out.stderr].concat();
    (out.status, String::from_utf8_lossy(&text).into_owned())
}

#[test]
fn each_input_feeds_only_its_own_outputs() {
    let ((out_a, port_a), (out_b, port_b)) = (receiver(), receiver());
    let (in_a, in_b) = (ephemeral_tcp_port(), ephemeral_tcp_port());
    let _guard = start(
        "two-inputs",
        None,
        &[
            route("a", true, "tcp", in_a, port_a),
            route("b", true, "tcp", in_b, port_b),
        ],
    );
    let mut a = connect_tcp_when_ready(in_a);
    let mut b = connect_tcp_when_ready(in_b);
    a.write_all(b"for a").unwrap();
    b.write_all(b"for b").unwrap();
    udp_expect(&out_a, b"for a", "output of a");
    udp_expect(&out_b, b"for b", "output of b");
    assert_nothing_arrives(&out_a, "output of a");
    assert_nothing_arrives(&out_b, "output of b");
}

#[test]
fn a_failed_input_leaves_the_others_running() {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let taken_port = taken.local_addr().unwrap().port();
    let (out, out_port) = receiver();
    let (input, health) = (ephemeral_tcp_port(), ephemeral_tcp_port());
    let _guard = start(
        "one-fails",
        Some(health),
        &[
            route("broken", true, "tcp", taken_port, out_port),
            route("fine", true, "tcp", input, out_port),
        ],
    );
    let mut stream = connect_tcp_when_ready(input);
    stream.write_all(b"still here").unwrap();
    udp_expect(&out, b"still here", "output");

    // The two inputs start side by side, so the failure may come later.
    let deadline = Instant::now() + Duration::from_secs(10);
    let response = loop {
        let response = get(health, "/health");
        if response.contains("degraded") || Instant::now() > deadline {
            break response;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains(r#""failed":["broken"]"#), "{response}");
    let metrics = get(health, "/metrics");
    assert!(metrics.contains(r#"route="broken""#) && metrics.contains(r#"route="fine""#));
}

#[test]
fn exits_with_code_1_once_every_input_has_failed() {
    let taken = [(); 2].map(|()| TcpListener::bind("127.0.0.1:0").unwrap());
    let routes: Vec<String> = taken
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let port = t.local_addr().unwrap().port();
            route(&format!("in{i}"), true, "tcp", port, 9)
        })
        .collect();
    let mut guard = start("all-fail", None, &routes);
    let (status, text) = wait_for_exit(&mut guard);
    assert_eq!(status.code(), Some(1), "{text}");
}

#[test]
fn an_input_that_is_off_does_not_listen() {
    let (on, off) = (ephemeral_tcp_port(), ephemeral_tcp_port());
    let _guard = start(
        "one-off",
        None,
        &[
            route("off", false, "tcp", off, 9),
            route("on", true, "tcp", on, 9),
        ],
    );
    connect_tcp_when_ready(on);
    std::thread::sleep(Duration::from_millis(300));
    assert!(TcpStream::connect(("127.0.0.1", off)).is_err());
}

#[test]
fn a_file_in_the_old_format_is_refused_with_advice() {
    let config = temp_config_path("old-format");
    std::fs::write(
        Path::new(&config),
        "[general]\n[source]\nprotocol = \"udp\"\nmode = \"server\"\n\
         address = \"127.0.0.1:0\"\n[[destinations]]\nprotocol = \"udp\"\n\
         mode = \"client\"\naddress = \"127.0.0.1:9\"\n",
    )
    .unwrap();
    let mut guard = ChildGuard {
        child: Some(spawn_relay(&config)),
        config,
    };
    let (status, text) = wait_for_exit(&mut guard);
    assert_eq!(status.code(), Some(1), "{text}");
    assert!(text.contains("0.8 and older"), "{text}");
}

/// Replace the inputs of a running relay.
fn change(guard: &ChildGuard, routes: &[String]) {
    std::fs::write(&guard.config, format!("[general]\n{}", routes.concat())).unwrap();
}

fn wait_until_closed(port: u16) {
    let deadline = Instant::now() + TCP_READY_TIMEOUT;
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < deadline, "port {port} stayed open");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn changing_inputs_live_leaves_the_others_connected() {
    let ((out, out_port), (out_b, port_b)) = (receiver(), receiver());
    let ports: Vec<u16> = (0..4).map(|_| ephemeral_tcp_port()).collect();
    let steady = route("steady", true, "tcp", ports[0], out_port);
    let guard = start(
        "live",
        None,
        &[route("b", true, "tcp", ports[1], port_b), steady.clone()],
    );
    let mut stream = connect_tcp_when_ready(ports[0]);
    let mut still_works = |text: &str| {
        stream.write_all(text.as_bytes()).unwrap();
        udp_expect(&out, text.as_bytes(), text);
    };
    still_works("at first");
    connect_tcp_when_ready(ports[1]);

    // Move one input to another port and add a third.
    change(
        &guard,
        &[
            steady.clone(),
            route("b", true, "tcp", ports[2], port_b),
            route("c", true, "tcp", ports[3], port_b),
        ],
    );
    let mut b = connect_tcp_when_ready(ports[2]);
    connect_tcp_when_ready(ports[3]);
    wait_until_closed(ports[1]);
    b.write_all(b"moved").unwrap();
    udp_expect(&out_b, b"moved", "output of b");
    still_works("after moving and adding");

    // Switch one off and remove the other.
    change(
        &guard,
        &[steady, route("b", false, "tcp", ports[2], port_b)],
    );
    wait_until_closed(ports[2]);
    wait_until_closed(ports[3]);
    still_works("after switching off and removing");
}

#[test]
fn the_only_input_can_be_replaced_live() {
    let (out, out_port) = receiver();
    let (before, after) = (ephemeral_tcp_port(), ephemeral_tcp_port());
    let mut guard = start(
        "replace-only",
        None,
        &[route("a", true, "tcp", before, out_port)],
    );
    connect_tcp_when_ready(before);
    change(&guard, &[route("a", true, "tcp", after, out_port)]);
    connect_tcp_when_ready(after)
        .write_all(b"replaced")
        .unwrap();
    udp_expect(&out, b"replaced", "output");

    // Replacing it with one that cannot start leaves nothing running.
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    change(&guard, &[route("a", true, "tcp", port, out_port)]);
    let (status, text) = wait_for_exit(&mut guard);
    assert_eq!(status.code(), Some(1), "{text}");
}

#[test]
fn a_failed_input_starts_again_once_it_is_changed() {
    let (out, out_port) = receiver();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let other = ephemeral_tcp_port();
    let fine = route("fine", true, "tcp", other, out_port);
    let guard = start(
        "retry",
        None,
        &[fine.clone(), route("a", true, "tcp", port, 9)],
    );
    connect_tcp_when_ready(other);
    std::thread::sleep(Duration::from_millis(300));
    drop(taken);
    change(&guard, &[fine, route("a", true, "tcp", port, out_port)]);
    connect_tcp_when_ready(port).write_all(b"again").unwrap();
    udp_expect(&out, b"again", "output");
}

/// An output that listens has to give up its port before its replacement,
/// here with a transform or on another input, can open it.
#[test]
fn a_listening_output_can_be_changed_and_moved_live() {
    let (in_a, in_b) = (ephemeral_tcp_port(), ephemeral_tcp_port());
    let (output, other) = (ephemeral_tcp_port(), ephemeral_tcp_port());
    let with_output = |name: &str, input: u16, output: u16, extra: &str| {
        format!(
            "{}[[routes.destinations]]\nprotocol = \"tcp\"\nmode = \"server\"\n\
             address = \"127.0.0.1:{output}\"\n{extra}",
            route(name, true, "tcp", input, 9)
        )
    };
    let b = with_output("b", in_b, other, "");
    let guard = start("listen", None, &[with_output("a", in_a, output, ""), b]);
    let mut stream_a = connect_tcp_when_ready(in_a);
    let mut stream_b = connect_tcp_when_ready(in_b);
    // Sends until the output, connected again if need be, has the text.
    let arrives = |stream: &mut TcpStream, text: &str| {
        let deadline = Instant::now() + TCP_READY_TIMEOUT;
        loop {
            let mut got = [0; 64];
            let mut reader = connect_tcp_when_ready(output);
            let wait = Some(Duration::from_millis(200));
            reader.set_read_timeout(wait).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            stream.write_all(text.as_bytes()).unwrap();
            if matches!(reader.read(&mut got), Ok(n) if got[..n] == *text.as_bytes()) {
                return;
            }
            assert!(Instant::now() < deadline, "{text} did not arrive");
        }
    };
    arrives(&mut stream_a, "ab");

    let swap = "[[routes.destinations.transforms]]\ntype = \"byte_swap_16\"\n";
    let b = with_output("b", in_b, other, "");
    change(&guard, &[with_output("a", in_a, output, swap), b]);
    let deadline = Instant::now() + TCP_READY_TIMEOUT;
    let mut got = [0; 2];
    while got != *b"dc" {
        assert!(Instant::now() < deadline, "the transform was not applied");
        let mut reader = connect_tcp_when_ready(output);
        let wait = Some(Duration::from_millis(200));
        reader.set_read_timeout(wait).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        stream_a.write_all(b"cd").unwrap();
        let _ = reader.read(&mut got);
    }

    // Trade the outputs of the two inputs.
    change(
        &guard,
        &[
            with_output("a", in_a, other, ""),
            with_output("b", in_b, output, ""),
        ],
    );
    arrives(&mut stream_b, "from b");
}
