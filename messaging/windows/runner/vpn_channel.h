// The built-in VPN on Windows (vpn_channel.cpp): lib/vpn/tunnel.dart's `ghost/vpn` channel, answered with the elevated
// helper uplink-vpn.exe (windows/vpn) and WireGuardNT beside the app.
#ifndef RUNNER_VPN_CHANNEL_H_
#define RUNNER_VPN_CHANNEL_H_

#include <flutter/binary_messenger.h>
#include <windows.h>

// Answers `ghost/vpn` and says the tunnel's state on `ghost/vpn/state`. [window] is the app's, for Windows' "run as
// administrator" prompt to come up over it.
void RegisterVpn(flutter::BinaryMessenger* messenger, HWND window);

// As the app's window goes: nothing more is said to Flutter, and the helper is let go (it takes the tunnel down).
void ShutdownVpn();

#endif
