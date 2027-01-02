# XGIMI XPR Tool

> [!CAUTION]
> **This tool is not associated with or endorsed by XGIMI.**  
> **Use at your own risk:** Altering your projector might void your warranty. You are fully responsible for any damage.  
> **Only tested with the Aura 3 (Max) mass-production model:** System version V1.7.269

xgimi-xpr-tool can modify XPR shifter/actuator parameters on XGIMI projectors over an ADB (Android Debug Bridge) connection. The main use case is reducing excessive noise with minimal image-quality loss. Because the available datasheets for the DLPC and XPR actuator are sparse (or nonexistent), every improvement was found through experimentation. The XPR waveform and has more parameters and is saved in an external EEPROM, but the internal XGIMI factory API only exposes gain and subframe delay parameters of the XPR driver.

## How to use

1. [Download the latest release](https://github.com/KarlK90/xgimi-xpr-tool/releases/latest) for your operating system and extract it.

- Windows needs the latest [Microsoft Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist?view=msvc-180#latest-supported-redistributable-version) installed

2. Enable Android Developer Options on your A3Max: **Settings -> System -> About -> Android TV OS build** (click 7 times).
3. Enable ADB Wireless Debugging on your A3Max: **Settings -> System -> Developer Options -> Wireless Debugging -> Enable**.
4. Run `xgimi-xpr-tool`.
5. Connect to your A3Max by clicking the automatically discovered mDNS device or by manually entering the IP address shown on the Wireless ADB page (use port 5555):

![](./docs/xpr_connection_ui.png)

6. Authorize the connecting debug device on your A3Max (choose "Always allow" for easy reconnection).
7. If the first connection attempt fails due to a timeout, try connecting again.
8. If the connection was successful, you can now modify the XPR parameters:

![](./docs/xpr_parameter_ui.png)

9. On the first run, click **Save Snapshot** so you can restore the factory parameters later with **Load Snapshot**.
10. Modify the XPR parameters to mitigate the XPR noise. See [Results](#results) for hints on what to try.

## Results

The following tables, screenshots and audio recordings demonstrate the before and after with my A3Max. The screenshot is a extreme close up of a 1px vertical line pattern.

### Before

**Settings:**

| Setting        | Channel 0 | Channel 1 |
| -------------- | --------- | --------- |
| DAC Gain       | 64        | 78        |
| Subframe Delay | 215       | 220       |

**Audio:**

[Click to listen: a3_max_factory.ogg](docs/a3_max_factory.ogg)

Very audible XPR humming noise.

**Screenshot:**

[Click to open: xpr_factory.jpg](docs/xpr_factory.jpg)

Perfect lines and clear seperation of pixels.

### After

**Settings:**

| Setting        | Channel 0 | Channel 1 |
| -------------- | --------- | --------- |
| DAC Gain       | 64        | 78        |
| Subframe Delay | 900       | 905       |

**Audio:**

[Click to listen: a3_max_mitigated.ogg](docs/a3_max_mitigated.ogg)

Completely silent, except for the fan noise.

**Screenshot:**

[Click to open: xpr_mitigated.jpg](docs/xpr_mitigated.jpg)

Slightly squigly verticals lines, and repeating dot pattern. Not visible from viewing distance.

## Building from Source

Install Rust and Cargo (e.g. via [rustup](https://rustup.rs/)), then clone the repository and build the binary:

```bash
# Clone the repository
git clone https://github.com/KarlK90/xgimi-xpr-tool.git
cd xgimi-xpr-tool

# Build the binary
cargo build --release

# The binary will be available at:
# target/release/xgimi-xpr-tool

# Or build and run directly
cargo run --release
```

## Implementation

xgimi-xpr-tool is a thin wrapper around the following shell commands on the projector, which interact with the XGIMI internal factory API of the `xgimi.hardware.gmpf.IDisplayManager` service:

```bash
# setDlpXPRMode(boolean)
service call xgimi.hardware.gmpf.IDisplayManager/default 44 i32 (0|1)

# getDlpXPRMode()
service call xgimi.hardware.gmpf.IDisplayManager/default 45

# setActuatorParam(json)
service call xgimi.hardware.gmpf.IDisplayManager/default 170 s16 '<json>'

# getActuatorParam(boolean)
service call xgimi.hardware.gmpf.IDisplayManager/default 171 i32 (0|1)

# getRainbowReductionStatus()
service call xgimi.hardware.gmpf.IDisplayManager/default 203

# getRainbowReductionLevel()
service call xgimi.hardware.gmpf.IDisplayManager/default 204

# setRainbowReductionStatus(int)
service call xgimi.hardware.gmpf.IDisplayManager/default 205 i32 (0|1)

# setRainbowReductionLevel(int)
service call xgimi.hardware.gmpf.IDisplayManager/default 206 i32 (1|2|3)
```

The functions have the following signature and purpose:

| Function ID | Function Signature                   | Purpose                                                                          |
| ----------: | ------------------------------------ | -------------------------------------------------------------------------------- |
|          44 | `void setDlpXPRMode(boolean z)`      | Set XPR enable/disable flag (runtime)                                            |
|          45 | `boolean getDlpXPRMode()`            | Read XPR enable/disable flag                                                     |
|         170 | `int setActuatorParam(String str)`   | Set actuator parameters from a JSON string                                       |
|         171 | `String getActuatorParam(boolean z)` | Read actuator parameters. `true` = device registers, `false` = CRI/stored config |
|         203 | `int getRainbowReductionStatus()`     | Read rainbow reduction status (`0` = off, `1` = on)                              |
|         204 | `int getRainbowReductionLevel()`      | Read rainbow reduction level (`1`-`3`)                                           |
|         205 | `boolean setRainbowReductionStatus(int i)` | Set rainbow reduction status (`0` = off, `1` = on)                          |
|         206 | `boolean setRainbowReductionLevel(int i)`  | Set rainbow reduction level (`1`-`3`)                                       |

### ActuatorParam JSON format

`getActuatorParam` returns and `setActuatorParam` accepts a JSON object with the following fields:

| Field                 | Range      | Description                                        |
| --------------------- | ---------- | -------------------------------------------------- |
| `Aact_fix_out_invert` | `0`/`1`    | Actuator A fix/output-invert flag                  |
| `Again`               | `0`-`255`  | DAC gain for coil A (XPR channel 0)                |
| `Alength`             | `0`-`4000` | Coil A segment length / subframe delay (µs)        |
| `Bact_fix_out_invert` | `0`/`1`    | Actuator B fix/output-invert flag                  |
| `Bgain`               | `0`-`255`  | DAC gain for coil B (mirrors A)                    |
| `Blength`             | `0`-`4000` | Coil B segment length / subframe delay (mirrors A) |
| `Cact_fix_out_invert` | `0`/`1`    | Actuator C fix/output-invert flag                  |
| `Cgain`               | `0`-`255`  | DAC gain for coil C (XPR channel 1)                |
| `Clength`             | `0`-`4000` | Coil C segment length / subframe delay (µs)        |
| `Dact_fix_out_invert` | `0`/`1`    | Actuator D fix/output-invert flag                  |
| `Dgain`               | `0`-`255`  | DAC gain for coil D (mirrors C)                    |
| `Dlength`             | `0`-`4000` | Coil D segment length / subframe delay (mirrors C) |
| `bSetImmediately`     | `0`/`1`    | Apply the stored parameters immediately            |
| `version`             | `1`        | Parameter format version                           |
| `CRC32`               | integer    | Checksum over the JSON body (see below)            |

For the A3Max, coils A and C are the active XPR channels 0 and 1. B and D mirror them in the API and are ignored during hardware apply.

#### Request (`setActuatorParam`)

`setActuatorParam` expects a JSON object where `CRC32` is the **first** field:

```json
{
  "CRC32": 155617093,
  "Aact_fix_out_invert": 0,
  "Again": 64,
  "Alength": 215,
  "Bact_fix_out_invert": 1,
  "Bgain": 64,
  "Blength": 215,
  "Cact_fix_out_invert": 0,
  "Cgain": 78,
  "Clength": 220,
  "Dact_fix_out_invert": 1,
  "Dgain": 78,
  "Dlength": 220,
  "bSetImmediately": 1,
  "version": 1
}
```

The checksum is a standard CRC32 with a custom finalization and is built over the whole JSON object.

#### Response (`getActuatorParam`)

`getActuatorParam` returns the same JSON object as a NUL-terminated UTF-16 string in the binder reply. Responses are parsed as regular JSON, so `CRC32` does not need to be first and field order is not significant. Example response:

```json
{
  "Aact_fix_out_invert": 0,
  "Again": 64,
  "Alength": 215,
  "Bact_fix_out_invert": 1,
  "Bgain": 64,
  "Blength": 215,
  "CRC32": 1599372114,
  "Cact_fix_out_invert": 0,
  "Cgain": 78,
  "Clength": 220,
  "Dact_fix_out_invert": 1,
  "Dgain": 78,
  "Dlength": 220,
  "bSetImmediately": 1,
  "version": 1
}
```

### Connection

xgimi-xpr-tool has a built-in ADB client that connects directly to your projector, runs these exact shell commands, and parses the output. I would have liked to create a custom APK that binds to the service and uses a type-safe interface, but a SELinux policy on the A3Max only allows XGIMI's own system apps to call/bind to it. So the `service` shell command is the only other way.

## License

Licensed under the GNU General Public License v2.0 (`GPL-2.0-only`). See [LICENSE](LICENSE) for the full license text.
