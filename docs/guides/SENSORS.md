# Drive temperatures and cooling on Linux

Open **Settings → Thermals** on a daemon that supports these controls. Each
switch starts off and works independently of CPU thermals. Save the daemon
settings after making changes. An older daemon hides unsupported controls.

## Drives

Enable **NVMe temperatures** for controllers that expose temperature channels
through Linux hwmon. **SATA temperatures** uses the kernel's `drivetemp`
module. Run `tinytop doctor` if SATA readings are missing. Reading a sleeping
disk can wake it or postpone spin-down. Leave SATA off if that matters.
An existing `drivetemp` entry under **Additional hwmon chips** separately
requests the legacy reader. Remove that entry too to stop those reads.

Drive temperatures follow the detail interval. The dashboard shows the
capture time between readings. Select **Grouped** in Thermals to see
**Drives**. Each channel has a separate history. The rolling status list
uses the channel closest to or furthest beyond its critical limit for each drive. A hardware path identifies the
slot, so a replacement in the same slot can share its predecessor's history.

## Fan speed and PWM

Read the chip names available to the account running TinyTop.

```sh
cat /sys/class/hwmon/hwmon*/name
```

Enable **Read fan speed and PWM duty** and enter the chip names to monitor,
separated by commas or new lines. Use 1 to 16 unique names with at most 32
lowercase letters, digits or underscores each. A chip must provide readable
`fanN_input` or `pwmN` files to show a value.

In the standard layout, **Fans and PWM** shows speed in RPM and the PWM
control signal as a percentage of 255. The two readings describe different
things. A fan can stop at low load, and 0 RPM is a valid sample. TinyTop
does not set fan speeds or raise stopped-fan alerts. In cockpit layouts,
look under **Power & Board** or the **Fans and PWM** panel on hosts that
only report cooling data. Missing channels stay absent.

On older Linux Apple machines, explicitly select `applesmc` to read a
fan exposed at `hwmonN/device/fan1_input`. If the driver exposes only
control files, or reading the input fails, TinyTop leaves RPM unavailable.
A PWM duty value alone cannot establish the rotor speed.
