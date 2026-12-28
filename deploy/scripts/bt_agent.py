#!/usr/bin/env python3
"""Minimal BlueZ D-Bus pairing agent (NoInputNoOutput) for Kamish speaker.

Allows phones to pair over Bluetooth Just Works without a PIN dialog and
automatically trusts paired devices so they can reconnect for A2DP audio.
"""

import logging
import signal
import sys

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

AGENT_INTERFACE = "org.bluez.Agent1"
AGENT_MANAGER_INTERFACE = "org.bluez.AgentManager1"
DEVICE_INTERFACE = "org.bluez.Device1"
PROPERTIES_INTERFACE = "org.freedesktop.DBus.Properties"
AGENT_PATH = "/org/kamish/bt_agent"
CAPABILITY = "NoInputNoOutput"

logging.basicConfig(
    level=logging.INFO,
    format="%(levelname)s: %(message)s",
)
log = logging.getLogger("kamish-bt-agent")


def set_trusted(bus: dbus.SystemBus, device_path: str) -> None:
    try:
        props = dbus.Interface(
            bus.get_object("org.bluez", device_path),
            PROPERTIES_INTERFACE,
        )
        props.Set(DEVICE_INTERFACE, "Trusted", dbus.Boolean(True))
        log.info("Marked device trusted: %s", device_path)
    except dbus.DBusException as exc:
        log.warning("Failed to mark device trusted (%s): %s", device_path, exc)


class KamishAgent(dbus.service.Object):
    def __init__(self, bus: dbus.SystemBus, path: str) -> None:
        super().__init__(bus, path)
        self.bus = bus

    @dbus.service.method(AGENT_INTERFACE, in_signature="", out_signature="")
    def Release(self) -> None:
        log.info("Agent released")

    @dbus.service.method(AGENT_INTERFACE, in_signature="os", out_signature="")
    def AuthorizeService(self, device: str, uuid: str) -> None:
        log.info("AuthorizeService: device=%s uuid=%s", device, uuid)
        set_trusted(self.bus, device)

    @dbus.service.method(AGENT_INTERFACE, in_signature="o", out_signature="s")
    def RequestPinCode(self, device: str) -> str:
        log.info("RequestPinCode: device=%s -> 0000", device)
        set_trusted(self.bus, device)
        return "0000"

    @dbus.service.method(AGENT_INTERFACE, in_signature="o", out_signature="u")
    def RequestPasskey(self, device: str) -> dbus.UInt32:
        log.info("RequestPasskey: device=%s -> 0", device)
        set_trusted(self.bus, device)
        return dbus.UInt32(0)

    @dbus.service.method(AGENT_INTERFACE, in_signature="ouq", out_signature="")
    def DisplayPasskey(self, device: str, passkey: int, entered: int) -> None:
        log.info("DisplayPasskey: device=%s passkey=%06u entered=%u", device, passkey, entered)

    @dbus.service.method(AGENT_INTERFACE, in_signature="os", out_signature="")
    def DisplayPinCode(self, device: str, pincode: str) -> None:
        log.info("DisplayPinCode: device=%s pincode=%s", device, pincode)

    @dbus.service.method(AGENT_INTERFACE, in_signature="ou", out_signature="")
    def RequestConfirmation(self, device: str, passkey: int) -> None:
        log.info("RequestConfirmation (auto-accept): device=%s passkey=%06u", device, passkey)
        set_trusted(self.bus, device)

    @dbus.service.method(AGENT_INTERFACE, in_signature="o", out_signature="")
    def RequestAuthorization(self, device: str) -> None:
        log.info("RequestAuthorization (auto-accept): device=%s", device)
        set_trusted(self.bus, device)

    @dbus.service.method(AGENT_INTERFACE, in_signature="", out_signature="")
    def Cancel(self) -> None:
        log.info("Pairing request cancelled")


def main() -> int:
    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    bus = dbus.SystemBus()

    KamishAgent(bus, AGENT_PATH)
    manager = dbus.Interface(
        bus.get_object("org.bluez", "/org/bluez"),
        AGENT_MANAGER_INTERFACE,
    )
    manager.RegisterAgent(AGENT_PATH, CAPABILITY)
    manager.RequestDefaultAgent(AGENT_PATH)
    log.info("Registered default BlueZ agent (%s) at %s", CAPABILITY, AGENT_PATH)

    loop = GLib.MainLoop()

    def _shutdown(_sig, _frame) -> None:
        log.info("Shutting down agent")
        try:
            manager.UnregisterAgent(AGENT_PATH)
        except dbus.DBusException:
            pass
        loop.quit()

    signal.signal(signal.SIGTERM, _shutdown)
    signal.signal(signal.SIGINT, _shutdown)
    loop.run()
    return 0


if __name__ == "__main__":
    sys.exit(main())
