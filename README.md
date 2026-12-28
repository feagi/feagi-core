# FEAGI

[![crates.io](https://img.shields.io/crates/v/feagi.svg)](https://crates.io/crates/feagi)
[![Documentation](https://docs.rs/feagi/badge.svg)](https://docs.rs/feagi)
[![License](https://img.shields.io/crates/l/feagi.svg)](https://github.com/feagi/feagi-core/blob/v0.1.3/LICENSE)

Build and run adaptive spiking neural networks for embodied systems.

FEAGI is an open-source Rust library that gives a body a brain. It runs the brain and connects it to the body's sensors
and motors. A body can be a robot, a machine, a smart home device or a simulation.

A brain is made of areas of spiking neurons: simple cells that send short pulses to each other, much like nerve cells do.
You decide which areas it has and how they are connected.

- **It learns while it runs.** Connections can grow stronger or weaker with experience, without a separate training phase.
- **You can change it while it runs.** On a computer, you can add areas or connect them differently without restarting
  the brain.
- **It fits many bodies.** It has ready-made inputs and outputs for cameras, sound, distance and force sensors, servos,
  wheel motors and more. Your program reads and drives the hardware.

**Status: early.** The library can still change between versions.

## One library, from small chips to computers

FEAGI is made to run brains on very different hardware. Each has its own neural engine, the part
that computes the neurons:

| Where the brain runs | Today |
| --- | --- |
| Computers, on all cores of the processor | Works on macOS and Linux. Windows isn't fully tested yet |
| ESP32-S3 chips, without an operating system | Early version, with limits: no learning yet, for example |
| Web browsers, through WebAssembly | Planned |
| Graphics cards | Planned |

**For an ESP32-S3, use the Chip Flasher in [Neurorobotics Studio](https://brainsforrobots.com).** It puts your brain on
the chip and sets up the pins for your sensors and motors. If your version of Studio doesn't have a Chip Flasher yet, run
your brain on a computer for now. This library has only the neural engine for the chip, not the firmware around it.

## How it works

Two parts work together:

- The **brain server** runs the brain.
- The **agent** is the part of your program that sends sensor values to the brain and receives motor values.

## Other ways to use FEAGI

- **[Neurorobotics Studio](https://brainsforrobots.com)** is a desktop app for macOS and Windows. Design brains, connect
  them to simulations and real bodies, and watch them work, without writing code.
- **[FEAGI Python SDK](https://github.com/feagi/feagi)** connects bodies to FEAGI from Python: `pip install feagi`.

Both bring their own FEAGI, so you don't need this library for them. Their current versions don't work with a brain
server from this library yet.

## Try it first

You need Rust 1.99 or newer and Git. Get the released version:

```sh
git clone --branch v0.1.3 https://github.com/feagi/feagi-core
cd feagi-core
```

Start a small brain in which a distance sensor moves a servo:

```sh
cargo run --example sensor_to_motor_brain --features runtime_feagi_design_server,old-formats
```

Leave it running. In a second terminal, in the same folder, connect a simulated body:

```sh
cargo run --example simple_agent --features zenoh
```

Press Enter there to let the brain move the simulated servo. You'll see lines with the distance and the servo's
position. Stop each program with Ctrl+C.

If the simulated body can't connect, check that the brain is still running. The body keeps trying by itself.

## Add FEAGI to your program

```sh
cargo add feagi
```

This gives you the basics only: no brain server, no neural engine and no agent. Switch on what your program
needs by naming its features, which are optional parts of the package:

| What you want to do | Feature to add |
| --- | --- |
| Connect a body to a brain | `zenoh` |
| Run a brain that bodies and other programs can connect to | `runtime_feagi_design_server` |
| Let programs that use the REST calls of earlier FEAGI versions talk to that server | also `old-formats` |
| Open brains made with earlier FEAGI versions in that server | also `old-formats` and `legacy-genomes` |

**Coming from version 0.0.72 or earlier?** Version 0.1.2 has a new architecture, so programs written for those versions
need changes. Cargo keeps them on the old version until you change the version number. Until 1.0, changes that break
your program come with a new middle number, such as 0.2.0.

## Run a brain in your own program

```sh
cargo add feagi --features runtime_feagi_design_server,old-formats
```

Start from [sensor_to_motor_brain.rs](https://github.com/feagi/feagi-core/blob/v0.1.3/examples/sensor_to_motor_brain.rs).
It loads a brain and starts the server.

Saving a running brain keeps its design and your edits, but not what it has learned.

**Before you open it to other computers:** the example accepts connections from your own computer only. Nobody has to
sign in, nothing is encrypted, and anyone who can connect can change the brain. They can also save brain files on the
computer that runs the brain, and replace existing ones. Open it to others only on a network you trust.

## Connect a body

```sh
cargo add feagi --features zenoh
```

This program sends the value of a distance sensor to a brain on the same computer, for example the one from
[Try it first](#try-it-first). Stop the simulated body from there before you start it:

```rust,no_run
use core::time::Duration;
use feagi::interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use feagi::io_units::{CorticalUnitSpawnRequest, SensorUnit, Unit};
use feagi::pns::agent::{AgentEvent, FeagiAgent};
use feagi::pns::registration::{AgentUuidBytes, FeagiAgentIdentifier};
use feagi::pns::safe_stop::SafeStop;

fn main() {
    // The address of the brain server
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_client_target("127.0.0.1:7446".parse().expect("The address should look like 127.0.0.1:7446"));
    let units = [CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity))
        .with_channel_size(0, [1, 1, 100])
        .expect("This size doesn't fit the sensor")];
    let mut agent = FeagiAgent::new(
        zenoh.build().expect("The network settings don't work"),
        // The brain keeps this agent's areas by it. Make your own once and keep it
        AgentUuidBytes::from_uuid_text("3d5e8c1a-7b24-4f69-a0d3-95c2e4b718f6").expect("This isn't a UUID"),
        FeagiAgentIdentifier::try_new("my_body").expect("This name can't be used"),
        &units,
        SafeStop::LeftToController,
    )
    .expect("The agent can't start");

    loop {
        match agent.next_event(Duration::from_secs(1)) {
            AgentEvent::Connected { .. } => println!("Connected"),
            AgentEvent::NotConnected(error) => println!("Not connected: {error}"),
            // The brain took a step. Send it the newest value, from 0 to 1
            AgentEvent::Burst(_) => match agent.set_sensor(0, 0, 0, &[0.5]) {
                Ok(()) => {
                    agent.send();
                }
                Err(error) => println!("Sensor value not used: {error}"),
            },
            _ => {}
        }
    }
}
```

**To add motors,** start from [simple_agent.rs](https://github.com/feagi/feagi-core/blob/v0.1.3/examples/simple_agent.rs):

- FEAGI doesn't stop motors by itself: your program has to. A motor that is already moving goes on until then.
- Your program gets no values for moving motors until it calls `allow_motion`. With real motors, call it only when a
  person says so, after every `Connected` event. After that, the brain can move the body at any time until the next
  `Connected`, even after a pause or after `Lost`, the event for a brain that can't be heard.
- `changed_motors`: These motors changed. They may now move differently, so make sure the embodiment is safe before you
  allow movement
- Safer: call `stop_without_brain` with 0.5 seconds first. You then have to call `allow_motion` again after every pause
  or loss. It gives `false` while the brain isn't ready or is too slow: 0.5 seconds needs at least 6 steps of the brain
  per second. Your program still has to stop the motors.
- Report the servo's real position, from 0 to 1, each time before you read its value, also in a pause. Without a fresh
  report it gets no command after a pause. Leave out failed readings.
- If the servo can't report its position, call `set_start_position` after each `Connected`, `Paused` and `Lost` event,
  with the last value you gave it. Do this only if it kept its power and nothing moved it: a wrong position makes it jump.
- Call `next_event` and read every motor's value at least 20 times a second. A servo read less often moves slower, and a
  wheel can stop late. With a slow brain, a wheel can also keep turning for four steps of the brain after its last
  command.
- If reading a motor gives `None` or `is_connected` gives `false`, put the motor in its safe state at once: stop a wheel,
  for example. While not connected, ignore its values: they can be old. Cutting the power can drop an arm or a load.

**Before you connect real motors:** give each motor its own timeout, so that it stops when this program hangs or
ends. Limit its speed and force, and keep an emergency stop that works without this program.

## More

- [Documentation](https://docs.rs/feagi)
- [Examples](https://github.com/feagi/feagi-core/tree/v0.1.3/examples)
- [Release notes](https://github.com/feagi/feagi-core/releases)
- [Website](https://feagi.org)
- [Questions and problems](https://github.com/feagi/feagi-core/issues)

The oldest supported Rust version is 1.99. A new release can raise it.

## Contributing

Report problems and suggest changes in the [issues](https://github.com/feagi/feagi-core/issues). Unless you say
otherwise, contributions you submit are licensed under the Apache License, Version 2.0, without additional terms.

## License

Copyright 2025-2026 Neuraville Inc.

Licensed under the Apache License, Version 2.0.
