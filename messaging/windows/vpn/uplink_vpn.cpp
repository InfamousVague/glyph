// uplink-vpn.exe: the Windows side of Uplink's built-in VPN (Matt, 2026-12-08: a VPN in the app, its exits the official
// relays). Making a network adapter takes an administrator, and Uplink runs as the person, so the app
// (windows/runner/vpn_channel.cpp) starts this beside itself with Windows' "run as administrator" (one UAC prompt each
// time the VPN is turned on), and it keeps the tunnel for as long as the app wants it.
//
// The tunnel is WireGuardNT (windows/wireguard-nt, wireguard.dll from download.wireguard.com, signed by WireGuard LLC;
// this checks that signature before loading it, since it sits in a folder the person can write to). The adapter is
// "Uplink"; everything is routed through it as WireGuardNT's own example and wireguard-windows do: each AllowedIPs
// prefix as a route on the adapter (0.0.0.0/0 and ::/0 here), with the adapter's interface metric 0, the driver itself
// keeping its own packets to the endpoint off the tunnel. Its DNS is the config's. Closing the adapter removes it, and
// its routes, addresses and DNS with it; Windows does the same if this process dies.
//
// Started as: uplink-vpn.exe --pipe <name> --token <hex> --app <pid>
// It makes the pipe \\.\pipe\<name> (first instance only, local clients only, open to this user alone) and lets one
// client in: the process <pid>, which must first say "hello <token>". Then, one message each way per request:
//   up\n<wg-quick config>  → ok | error <code> <words>   (again with a new config: the tunnel is remade with it)
//   stats                  → stats <rx> <tx>
//   state                  → state on|off
//   down                   → ok, and it ends
// The pipe broken, the app gone, or no client within 30 seconds: the tunnel is taken down and it ends.
#include <winsock2.h>
#include <windows.h>
#include <ws2tcpip.h>
#include <iphlpapi.h>
#include <sddl.h>
#include <shellapi.h>
#include <softpub.h>
#include <wincrypt.h>
#include <wintrust.h>

#include <share.h>

#include <cctype>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwctype>
#include <string>
#include <vector>

#include "wireguard.h"

namespace {

// The adapter's fixed GUID, so Windows keeps one network profile for it rather than a new "Network N" each time.
constexpr GUID kAdapterGuid = {0x7c1f2b6e, 0x58d4, 0x4a8e, {0x9b, 0x31, 0x2e, 0x6a, 0x0d, 0x4c, 0x91, 0x5f}};
constexpr wchar_t kAdapterName[] = L"Uplink";
constexpr DWORD kMessageMost = 64 * 1024;

FILE* g_log = nullptr;

void Log(const wchar_t* format, ...) {
  if (!g_log) return;
  SYSTEMTIME t;
  GetLocalTime(&t);
  fwprintf(g_log, L"%02u:%02u:%02u.%03u ", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
  va_list args;
  va_start(args, format);
  vfwprintf(g_log, format, args);
  va_end(args);
  fputwc(L'\n', g_log);
  fflush(g_log);
}

void CALLBACK DriverLog(WIREGUARD_LOGGER_LEVEL level, DWORD64 timestamp, LPCWSTR message) {
  Log(L"[wireguard %d] %ls", static_cast<int>(level), message);
}

bool Fail(std::string* why, const char* words) {
  *why = words;
  return false;
}

bool Fail(std::string* code, const char* said, std::string* why, const std::string& words) {
  *code = said;
  *why = words;
  return false;
}

std::wstring Wide(const std::string& s) {
  if (s.empty()) return std::wstring();
  int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
  std::wstring w(static_cast<size_t>(n), L'\0');
  MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), w.data(), n);
  return w;
}

std::string Trim(const std::string& s) {
  size_t a = s.find_first_not_of(" \t\r\n");
  if (a == std::string::npos) return std::string();
  size_t b = s.find_last_not_of(" \t\r\n");
  return s.substr(a, b - a + 1);
}

std::string Lower(std::string s) {
  for (char& c : s) c = static_cast<char>(tolower(static_cast<unsigned char>(c)));
  return s;
}

std::vector<std::string> SplitList(const std::string& s) {
  std::vector<std::string> out;
  size_t at = 0;
  while (at <= s.size()) {
    size_t comma = s.find(',', at);
    if (comma == std::string::npos) comma = s.size();
    std::string piece = Trim(s.substr(at, comma - at));
    if (!piece.empty()) out.push_back(piece);
    at = comma + 1;
  }
  return out;
}

// ---- The config: wg-quick's words, as lib/vpn/tunnel.dart's wgQuickConfig writes them ----

struct Prefix {
  SOCKADDR_INET address;
  BYTE cidr;
};

struct Config {
  BYTE privateKey[WIREGUARD_KEY_LENGTH] = {};
  BYTE publicKey[WIREGUARD_KEY_LENGTH] = {};
  BYTE presharedKey[WIREGUARD_KEY_LENGTH] = {};
  bool hasPrivate = false, hasPublic = false, hasPreshared = false, hasEndpoint = false;
  std::vector<Prefix> addresses;
  std::vector<Prefix> allowed;
  std::vector<std::string> dns4, dns6;
  SOCKADDR_INET endpoint = {};
  WORD keepalive = 0;
  WORD listenPort = 0;
  ULONG mtu = 1420;
};

bool Key(const std::string& text, BYTE* out) {
  BYTE buffer[64];
  DWORD length = sizeof(buffer);
  if (!CryptStringToBinaryA(text.c_str(), 0, CRYPT_STRING_BASE64, buffer, &length, nullptr, nullptr)) return false;
  if (length != WIREGUARD_KEY_LENGTH) return false;
  memcpy(out, buffer, WIREGUARD_KEY_LENGTH);
  SecureZeroMemory(buffer, sizeof(buffer));
  return true;
}

bool Address(const std::string& text, SOCKADDR_INET* out) {
  memset(out, 0, sizeof(*out));
  if (inet_pton(AF_INET, text.c_str(), &out->Ipv4.sin_addr) == 1) {
    out->si_family = AF_INET;
    return true;
  }
  if (inet_pton(AF_INET6, text.c_str(), &out->Ipv6.sin6_addr) == 1) {
    out->si_family = AF_INET6;
    return true;
  }
  return false;
}

bool ParsePrefix(const std::string& text, Prefix* out) {
  size_t slash = text.find('/');
  if (!Address(Trim(text.substr(0, slash)), &out->address)) return false;
  int most = out->address.si_family == AF_INET ? 32 : 128;
  int cidr = most;
  if (slash != std::string::npos) {
    std::string bits = Trim(text.substr(slash + 1));
    if (bits.empty() || bits.size() > 3 || bits.find_first_not_of("0123456789") != std::string::npos) return false;
    cidr = atoi(bits.c_str());
    if (cidr > most) return false;
  }
  out->cidr = static_cast<BYTE>(cidr);
  return true;
}

// host:port, [v6]:port; a name is looked up (the app sends an address).
bool ParseEndpoint(const std::string& text, SOCKADDR_INET* out) {
  std::string host, port;
  if (!text.empty() && text[0] == '[') {
    size_t close = text.find(']');
    if (close == std::string::npos || close + 1 >= text.size() || text[close + 1] != ':') return false;
    host = text.substr(1, close - 1);
    port = text.substr(close + 2);
  } else {
    size_t colon = text.rfind(':');
    if (colon == std::string::npos) return false;
    host = text.substr(0, colon);
    port = text.substr(colon + 1);
  }
  if (port.empty() || port.size() > 5 || port.find_first_not_of("0123456789") != std::string::npos) return false;
  int number = atoi(port.c_str());
  if (number <= 0 || number > 65535) return false;
  if (!Address(host, out)) {
    ADDRINFOA hints = {};
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_DGRAM;
    ADDRINFOA* found = nullptr;
    if (getaddrinfo(host.c_str(), nullptr, &hints, &found) != 0 || !found) return false;
    memset(out, 0, sizeof(*out));
    for (ADDRINFOA* a = found; a; a = a->ai_next) {
      if (a->ai_family == AF_INET) {
        memcpy(&out->Ipv4, a->ai_addr, sizeof(out->Ipv4));
        break;
      }
      if (a->ai_family == AF_INET6 && out->si_family != AF_INET6) memcpy(&out->Ipv6, a->ai_addr, sizeof(out->Ipv6));
    }
    freeaddrinfo(found);
    if (out->si_family != AF_INET && out->si_family != AF_INET6) return false;
  }
  u_short net = htons(static_cast<u_short>(number));
  if (out->si_family == AF_INET) {
    out->Ipv4.sin_port = net;
  } else {
    out->Ipv6.sin6_port = net;
  }
  return true;
}

// Reads [text] into [config]; false with [why] where it can't be used.
bool ParseConfig(const std::string& text, Config* config, std::string* why) {
  std::string section;
  int peers = 0;
  size_t at = 0;
  while (at < text.size()) {
    size_t end = text.find('\n', at);
    if (end == std::string::npos) end = text.size();
    std::string line = text.substr(at, end - at);
    at = end + 1;
    size_t hash = line.find('#');
    if (hash != std::string::npos) line = line.substr(0, hash);
    line = Trim(line);
    if (line.empty()) continue;
    if (line[0] == '[') {
      section = Lower(line);
      if (section == "[peer]" && ++peers > 1) return Fail(why, "one peer only");
      continue;
    }
    size_t equals = line.find('=');
    if (equals == std::string::npos) return Fail(why, "a line with no =");
    std::string key = Lower(Trim(line.substr(0, equals)));
    std::string value = Trim(line.substr(equals + 1));
    if (section == "[interface]") {
      if (key == "privatekey") {
        if (!Key(value, config->privateKey)) return Fail(why, "the private key");
        config->hasPrivate = true;
      } else if (key == "address") {
        for (const std::string& a : SplitList(value)) {
          Prefix p;
          if (!ParsePrefix(a, &p)) return Fail(why, "an address");
          config->addresses.push_back(p);
        }
      } else if (key == "dns") {
        for (const std::string& d : SplitList(value)) {
          SOCKADDR_INET ip;
          // A search domain is not used here.
          if (!Address(d, &ip)) continue;
          (ip.si_family == AF_INET ? config->dns4 : config->dns6).push_back(d);
        }
      } else if (key == "mtu") {
        int mtu = atoi(value.c_str());
        if (mtu < 576 || mtu > 65535) return Fail(why, "the MTU");
        config->mtu = static_cast<ULONG>(mtu);
      } else if (key == "listenport") {
        int port = atoi(value.c_str());
        if (port < 0 || port > 65535) return Fail(why, "the listen port");
        config->listenPort = static_cast<WORD>(port);
      }
    } else if (section == "[peer]") {
      if (key == "publickey") {
        if (!Key(value, config->publicKey)) return Fail(why, "the peer's key");
        config->hasPublic = true;
      } else if (key == "presharedkey") {
        if (!Key(value, config->presharedKey)) return Fail(why, "the preshared key");
        config->hasPreshared = true;
      } else if (key == "allowedips") {
        for (const std::string& a : SplitList(value)) {
          Prefix p;
          if (!ParsePrefix(a, &p)) return Fail(why, "an allowed IP");
          config->allowed.push_back(p);
        }
      } else if (key == "endpoint") {
        if (!ParseEndpoint(value, &config->endpoint)) return Fail(why, "the endpoint");
        config->hasEndpoint = true;
      } else if (key == "persistentkeepalive") {
        int seconds = value == "off" ? 0 : atoi(value.c_str());
        if (seconds < 0 || seconds > 65535) return Fail(why, "the keepalive");
        config->keepalive = static_cast<WORD>(seconds);
      }
    }
  }
  if (!config->hasPrivate) return Fail(why, "no private key");
  if (!config->hasPublic) return Fail(why, "no peer");
  if (!config->hasEndpoint) return Fail(why, "no endpoint");
  if (config->addresses.empty()) return Fail(why, "no address");
  return true;
}

// ---- wireguard.dll, loaded only as WireGuard LLC signed it ----

WIREGUARD_CREATE_ADAPTER_FUNC* WireGuardCreateAdapter;
WIREGUARD_OPEN_ADAPTER_FUNC* WireGuardOpenAdapter;
WIREGUARD_CLOSE_ADAPTER_FUNC* WireGuardCloseAdapter;
WIREGUARD_GET_ADAPTER_LUID_FUNC* WireGuardGetAdapterLUID;
WIREGUARD_SET_LOGGER_FUNC* WireGuardSetLogger;
WIREGUARD_SET_ADAPTER_LOGGING_FUNC* WireGuardSetAdapterLogging;
WIREGUARD_SET_ADAPTER_STATE_FUNC* WireGuardSetAdapterState;
WIREGUARD_GET_CONFIGURATION_FUNC* WireGuardGetConfiguration;
WIREGUARD_SET_CONFIGURATION_FUNC* WireGuardSetConfiguration;

std::wstring BesideMe(const wchar_t* name) {
  wchar_t path[MAX_PATH * 2];
  DWORD n = GetModuleFileNameW(nullptr, path, MAX_PATH * 2);
  if (n == 0 || n >= MAX_PATH * 2) return std::wstring();
  std::wstring dir(path, n);
  size_t slash = dir.find_last_of(L"\\/");
  return dir.substr(0, slash + 1) + name;
}

// Whether [path] carries a good Authenticode signature whose signer is WireGuard LLC.
bool SignedByWireGuard(const std::wstring& path) {
  WINTRUST_FILE_INFO file = {};
  file.cbStruct = sizeof(file);
  file.pcwszFilePath = path.c_str();
  WINTRUST_DATA data = {};
  data.cbStruct = sizeof(data);
  data.dwUIChoice = WTD_UI_NONE;
  data.fdwRevocationChecks = WTD_REVOKE_NONE;
  data.dwUnionChoice = WTD_CHOICE_FILE;
  data.pFile = &file;
  data.dwStateAction = WTD_STATEACTION_VERIFY;
  GUID action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
  LONG trust = WinVerifyTrust(static_cast<HWND>(INVALID_HANDLE_VALUE), &action, &data);
  bool ok = false;
  if (trust == ERROR_SUCCESS) {
    CRYPT_PROVIDER_DATA* provider = WTHelperProvDataFromStateData(data.hWVTStateData);
    CRYPT_PROVIDER_SGNR* signer = provider ? WTHelperGetProvSignerFromChain(provider, 0, FALSE, 0) : nullptr;
    if (signer && signer->csCertChain > 0 && signer->pasCertChain[0].pCert) {
      wchar_t name[256] = {};
      CertGetNameStringW(signer->pasCertChain[0].pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, nullptr, name, 256);
      ok = wcscmp(name, L"WireGuard LLC") == 0;
      Log(L"wireguard.dll signed by %ls", name);
    }
  } else {
    Log(L"wireguard.dll's signature: 0x%08lx", static_cast<unsigned long>(trust));
  }
  data.dwStateAction = WTD_STATEACTION_CLOSE;
  WinVerifyTrust(static_cast<HWND>(INVALID_HANDLE_VALUE), &action, &data);
  return ok;
}

HMODULE g_wireguard = nullptr;

bool LoadWireGuard() {
  if (g_wireguard) return true;
  std::wstring path = BesideMe(L"wireguard.dll");
  // Held open, not to be written or replaced, from its check until it is loaded.
  HANDLE hold = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, 0, nullptr);
  if (hold == INVALID_HANDLE_VALUE) {
    Log(L"no wireguard.dll at %ls (%lu)", path.c_str(), GetLastError());
    return false;
  }
  if (!SignedByWireGuard(path)) {
    CloseHandle(hold);
    return false;
  }
  HMODULE dll = LoadLibraryExW(path.c_str(), nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
  CloseHandle(hold);
  if (!dll) {
    Log(L"wireguard.dll did not load (%lu)", GetLastError());
    return false;
  }
#define X(Name) ((*reinterpret_cast<FARPROC*>(&Name) = GetProcAddress(dll, #Name)) == nullptr)
  if (X(WireGuardCreateAdapter) || X(WireGuardOpenAdapter) || X(WireGuardCloseAdapter) || X(WireGuardGetAdapterLUID) ||
      X(WireGuardSetLogger) || X(WireGuardSetAdapterLogging) || X(WireGuardSetAdapterState) ||
      X(WireGuardGetConfiguration) || X(WireGuardSetConfiguration)) {
#undef X
    Log(L"wireguard.dll lacks a function");
    FreeLibrary(dll);
    return false;
  }
  g_wireguard = dll;
  WireGuardSetLogger(DriverLog);
  return true;
}

// ---- The tunnel ----

// SetInterfaceDnsSettings (Windows 10 2004 on), looked up rather than linked: its struct as netioapi.h has it.
struct DnsSettings {
  ULONG Version;
  ULONG64 Flags;
  PWSTR Domain;
  PWSTR NameServer;
  PWSTR SearchList;
  ULONG RegistrationEnabled;
  ULONG RegisterAdapterName;
  ULONG EnableLLMNR;
  ULONG QueryAdapterName;
  PWSTR ProfileNameServer;
};
using SetDnsFunc = DWORD(WINAPI*)(GUID, const DnsSettings*);
constexpr ULONG64 kDnsIpv6 = 0x0001, kDnsNameServer = 0x0002;

WIREGUARD_ADAPTER_HANDLE g_adapter = nullptr;
NET_LUID g_luid = {};
std::vector<MIB_IPFORWARD_ROW2> g_routes;

void Down() {
  if (!g_adapter) return;
  WireGuardSetAdapterState(g_adapter, WIREGUARD_ADAPTER_STATE_DOWN);
  for (MIB_IPFORWARD_ROW2& route : g_routes) DeleteIpForwardEntry2(&route);
  g_routes.clear();
  // Made here, so closing it removes it, and its addresses and DNS with it.
  WireGuardCloseAdapter(g_adapter);
  g_adapter = nullptr;
  Log(L"down");
}

void SetDns(const std::vector<std::string>& servers, bool v6) {
  if (servers.empty()) return;
  static SetDnsFunc setDns = reinterpret_cast<SetDnsFunc>(
      GetProcAddress(GetModuleHandleW(L"iphlpapi.dll"), "SetInterfaceDnsSettings"));
  if (!setDns) {
    Log(L"no SetInterfaceDnsSettings on this Windows: the DNS is left as it is");
    return;
  }
  GUID guid;
  if (ConvertInterfaceLuidToGuid(&g_luid, &guid) != NO_ERROR) return;
  std::string joined;
  for (const std::string& s : servers) joined += (joined.empty() ? "" : ",") + s;
  std::wstring list = Wide(joined);
  DnsSettings settings = {};
  settings.Version = 1;
  settings.Flags = kDnsNameServer | (v6 ? kDnsIpv6 : 0);
  settings.NameServer = list.data();
  DWORD e = setDns(guid, &settings);
  Log(L"DNS (%ls) %ls: %lu", v6 ? L"v6" : L"v4", list.c_str(), e);
}

bool Up(const Config& c, std::string* code, std::string* why) {
  Down();
  if (!LoadWireGuard()) return Fail(code, "driver", why, "wireguard.dll could not be used");
  g_adapter = WireGuardCreateAdapter(kAdapterName, kAdapterName, &kAdapterGuid);
  if (!g_adapter) {
    DWORD e = GetLastError();
    Log(L"create adapter: %lu", e);
    return Fail(code, "adapter", why, "the adapter could not be made (" + std::to_string(e) + ")");
  }
  WireGuardSetAdapterLogging(g_adapter, WIREGUARD_ADAPTER_LOG_ON);
  WireGuardGetAdapterLUID(g_adapter, &g_luid);

  // The interface, its one peer and the peer's allowed IPs, one after another.
  size_t bytes = sizeof(WIREGUARD_INTERFACE) + sizeof(WIREGUARD_PEER) + c.allowed.size() * sizeof(WIREGUARD_ALLOWED_IP);
  std::vector<DWORD64> buffer((bytes + sizeof(DWORD64) - 1) / sizeof(DWORD64), 0);
  auto* iface = reinterpret_cast<WIREGUARD_INTERFACE*>(buffer.data());
  iface->Flags = WIREGUARD_INTERFACE_HAS_PRIVATE_KEY | WIREGUARD_INTERFACE_REPLACE_PEERS;
  if (c.listenPort) {
    iface->Flags |= WIREGUARD_INTERFACE_HAS_LISTEN_PORT;
    iface->ListenPort = c.listenPort;
  }
  memcpy(iface->PrivateKey, c.privateKey, WIREGUARD_KEY_LENGTH);
  iface->PeersCount = 1;
  auto* peer = reinterpret_cast<WIREGUARD_PEER*>(iface + 1);
  peer->Flags = WIREGUARD_PEER_HAS_PUBLIC_KEY | WIREGUARD_PEER_HAS_ENDPOINT | WIREGUARD_PEER_HAS_PERSISTENT_KEEPALIVE |
                WIREGUARD_PEER_REPLACE_ALLOWED_IPS;
  memcpy(peer->PublicKey, c.publicKey, WIREGUARD_KEY_LENGTH);
  if (c.hasPreshared) {
    peer->Flags |= WIREGUARD_PEER_HAS_PRESHARED_KEY;
    memcpy(peer->PresharedKey, c.presharedKey, WIREGUARD_KEY_LENGTH);
  }
  peer->PersistentKeepalive = c.keepalive;
  peer->Endpoint = c.endpoint;
  peer->AllowedIPsCount = static_cast<DWORD>(c.allowed.size());
  auto* allowed = reinterpret_cast<WIREGUARD_ALLOWED_IP*>(peer + 1);
  for (size_t i = 0; i < c.allowed.size(); i++) {
    const Prefix& p = c.allowed[i];
    allowed[i].AddressFamily = p.address.si_family;
    if (p.address.si_family == AF_INET) {
      allowed[i].Address.V4 = p.address.Ipv4.sin_addr;
    } else {
      allowed[i].Address.V6 = p.address.Ipv6.sin6_addr;
    }
    allowed[i].Cidr = p.cidr;
  }
  BOOL set = WireGuardSetConfiguration(g_adapter, iface, static_cast<DWORD>(bytes));
  DWORD setError = GetLastError();
  SecureZeroMemory(buffer.data(), buffer.size() * sizeof(DWORD64));
  if (!set) {
    Log(L"set configuration: %lu", setError);
    Down();
    return Fail(code, "config", why, "the tunnel's configuration was refused (" + std::to_string(setError) + ")");
  }

  // The adapter first among the computer's: metric 0, both families, and the config's MTU.
  for (ADDRESS_FAMILY family : {static_cast<ADDRESS_FAMILY>(AF_INET), static_cast<ADDRESS_FAMILY>(AF_INET6)}) {
    MIB_IPINTERFACE_ROW row;
    InitializeIpInterfaceEntry(&row);
    row.InterfaceLuid = g_luid;
    row.Family = family;
    DWORD e = GetIpInterfaceEntry(&row);
    if (e != NO_ERROR) {
      // IPv6 turned off on this computer: nothing of the tunnel's goes that way.
      Log(L"interface (%d): %lu", static_cast<int>(family), e);
      continue;
    }
    row.UseAutomaticMetric = FALSE;
    row.Metric = 0;
    row.NlMtu = c.mtu;
    if (family == AF_INET) row.SitePrefixLength = 0;
    e = SetIpInterfaceEntry(&row);
    if (e != NO_ERROR) Log(L"set interface (%d): %lu", static_cast<int>(family), e);
  }

  for (const Prefix& p : c.addresses) {
    MIB_UNICASTIPADDRESS_ROW row;
    InitializeUnicastIpAddressEntry(&row);
    row.InterfaceLuid = g_luid;
    row.Address = p.address;
    row.OnLinkPrefixLength = p.cidr;
    row.DadState = IpDadStatePreferred;
    DWORD e = CreateUnicastIpAddressEntry(&row);
    if (e != NO_ERROR && e != ERROR_OBJECT_ALREADY_EXISTS) {
      Log(L"address: %lu", e);
      Down();
      return Fail(code, "address", why, "the tunnel's address could not be set (" + std::to_string(e) + ")");
    }
  }

  // Everything the peer takes, through the adapter. The driver keeps its own packets to the endpoint on the way they
  // would go without the tunnel, so no route of its own is needed for it.
  for (const Prefix& p : c.allowed) {
    MIB_IPFORWARD_ROW2 route;
    InitializeIpForwardEntry(&route);
    route.InterfaceLuid = g_luid;
    route.DestinationPrefix.Prefix = p.address;
    route.DestinationPrefix.PrefixLength = p.cidr;
    route.NextHop.si_family = p.address.si_family;
    route.Metric = 0;
    DWORD e = CreateIpForwardEntry2(&route);
    if (e == NO_ERROR || e == ERROR_OBJECT_ALREADY_EXISTS) {
      g_routes.push_back(route);
    } else if (p.address.si_family == AF_INET) {
      Log(L"route (v4 /%u): %lu", p.cidr, e);
      Down();
      return Fail(code, "route", why, "the tunnel's route could not be set (" + std::to_string(e) + ")");
    } else {
      Log(L"route (v6 /%u): %lu (IPv6 off here?)", p.cidr, e);
    }
  }

  SetDns(c.dns4, false);
  SetDns(c.dns6, true);

  if (!WireGuardSetAdapterState(g_adapter, WIREGUARD_ADAPTER_STATE_UP)) {
    DWORD e = GetLastError();
    Log(L"adapter up: %lu", e);
    Down();
    return Fail(code, "up", why, "the adapter could not be brought up (" + std::to_string(e) + ")");
  }
  Log(L"up: %zu addresses, %zu routes", c.addresses.size(), g_routes.size());
  return true;
}

bool Stats(DWORD64* rx, DWORD64* tx) {
  *rx = *tx = 0;
  if (!g_adapter) return false;
  DWORD bytes = 4096;
  std::vector<DWORD64> buffer;
  for (int tries = 0; tries < 8; tries++) {
    buffer.assign((bytes + sizeof(DWORD64) - 1) / sizeof(DWORD64), 0);
    DWORD size = static_cast<DWORD>(buffer.size() * sizeof(DWORD64));
    auto* iface = reinterpret_cast<WIREGUARD_INTERFACE*>(buffer.data());
    if (WireGuardGetConfiguration(g_adapter, iface, &size)) {
      auto* peer = reinterpret_cast<WIREGUARD_PEER*>(iface + 1);
      for (DWORD i = 0; i < iface->PeersCount; i++) {
        *rx += peer->RxBytes;
        *tx += peer->TxBytes;
        peer = reinterpret_cast<WIREGUARD_PEER*>(reinterpret_cast<WIREGUARD_ALLOWED_IP*>(peer + 1) + peer->AllowedIPsCount);
      }
      SecureZeroMemory(buffer.data(), buffer.size() * sizeof(DWORD64));
      return true;
    }
    if (GetLastError() != ERROR_MORE_DATA) return false;
    bytes = size;
  }
  return false;
}

// ---- The pipe ----

HANDLE g_app = nullptr;

// One whole message from [pipe] into [out]; false when the pipe broke or the app went.
bool ReadMessage(HANDLE pipe, std::string* out) {
  out->clear();
  std::vector<char> buffer(kMessageMost);
  OVERLAPPED ov = {};
  ov.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
  bool ok = false;
  for (;;) {
    ResetEvent(ov.hEvent);
    DWORD got = 0;
    BOOL done = ReadFile(pipe, buffer.data(), kMessageMost, nullptr, &ov);
    if (!done && GetLastError() == ERROR_IO_PENDING) {
      HANDLE waits[2] = {ov.hEvent, g_app};
      DWORD w = WaitForMultipleObjects(2, waits, FALSE, INFINITE);
      if (w != WAIT_OBJECT_0) {
        CancelIoEx(pipe, &ov);
        GetOverlappedResult(pipe, &ov, &got, TRUE);
        break;
      }
    } else if (!done && GetLastError() != ERROR_MORE_DATA) {
      break;
    }
    if (GetOverlappedResult(pipe, &ov, &got, TRUE)) {
      out->append(buffer.data(), got);
      ok = true;
      break;
    }
    if (GetLastError() != ERROR_MORE_DATA) break;
    out->append(buffer.data(), got);
    if (out->size() > kMessageMost * 4) break;
  }
  CloseHandle(ov.hEvent);
  SecureZeroMemory(buffer.data(), buffer.size());
  return ok;
}

bool WriteMessage(HANDLE pipe, const std::string& text) {
  OVERLAPPED ov = {};
  ov.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
  DWORD wrote = 0;
  BOOL done = WriteFile(pipe, text.data(), static_cast<DWORD>(text.size()), nullptr, &ov);
  if (done || GetLastError() == ERROR_IO_PENDING) done = GetOverlappedResult(pipe, &ov, &wrote, TRUE);
  CloseHandle(ov.hEvent);
  return done && wrote == text.size();
}

// A pipe that this user alone (and the system) may open, from this computer, at medium integrity or above.
HANDLE MakePipe(const std::wstring& name) {
  HANDLE token = nullptr;
  if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return INVALID_HANDLE_VALUE;
  std::vector<BYTE> user(512);
  DWORD size = 0;
  BOOL got = GetTokenInformation(token, TokenUser, user.data(), static_cast<DWORD>(user.size()), &size);
  CloseHandle(token);
  if (!got) return INVALID_HANDLE_VALUE;
  wchar_t* sid = nullptr;
  if (!ConvertSidToStringSidW(reinterpret_cast<TOKEN_USER*>(user.data())->User.Sid, &sid)) return INVALID_HANDLE_VALUE;
  std::wstring sddl = std::wstring(L"D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;") + sid + L")S:(ML;;NW;;;ME)";
  LocalFree(sid);
  PSECURITY_DESCRIPTOR descriptor = nullptr;
  if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &descriptor, nullptr)) {
    return INVALID_HANDLE_VALUE;
  }
  SECURITY_ATTRIBUTES sa = {static_cast<DWORD>(sizeof(SECURITY_ATTRIBUTES)), descriptor, FALSE};
  HANDLE pipe = CreateNamedPipeW((L"\\\\.\\pipe\\" + name).c_str(),
                                 PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                                 PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1,
                                 kMessageMost, kMessageMost, 0, &sa);
  LocalFree(descriptor);
  return pipe;
}

// The app, and no other process, on the pipe within 30 seconds.
bool AwaitApp(HANDLE pipe, DWORD appPid) {
  OVERLAPPED ov = {};
  ov.hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
  bool connected = ConnectNamedPipe(pipe, &ov) != FALSE;
  DWORD e = GetLastError();
  if (!connected && e == ERROR_PIPE_CONNECTED) {
    connected = true;
  } else if (!connected && e == ERROR_IO_PENDING) {
    HANDLE waits[2] = {ov.hEvent, g_app};
    DWORD w = WaitForMultipleObjects(2, waits, FALSE, 30000);
    DWORD ignored = 0;
    if (w == WAIT_OBJECT_0) {
      connected = GetOverlappedResult(pipe, &ov, &ignored, FALSE) != FALSE;
    } else {
      CancelIoEx(pipe, &ov);
      GetOverlappedResult(pipe, &ov, &ignored, TRUE);
    }
  }
  CloseHandle(ov.hEvent);
  if (!connected) return false;
  ULONG client = 0;
  if (!GetNamedPipeClientProcessId(pipe, &client) || client != appPid) {
    Log(L"a client that is not the app (%lu)", client);
    return false;
  }
  return true;
}

bool SameSecret(const std::string& a, const std::string& b) {
  if (a.size() != b.size()) return false;
  unsigned char differ = 0;
  for (size_t i = 0; i < a.size(); i++) differ |= static_cast<unsigned char>(a[i] ^ b[i]);
  return differ == 0;
}

int Serve(HANDLE pipe, const std::string& token) {
  std::string message;
  if (!ReadMessage(pipe, &message) || !SameSecret(message, "hello " + token)) {
    Log(L"no hello from the app");
    return 3;
  }
  if (!WriteMessage(pipe, "ok")) return 3;
  for (;;) {
    if (!ReadMessage(pipe, &message)) {
      Log(L"the app went");
      break;
    }
    std::string reply;
    if (message.rfind("up\n", 0) == 0) {
      Config config;
      std::string code, why;
      bool ok = false;
      if (ParseConfig(message.substr(3), &config, &why)) {
        ok = Up(config, &code, &why);
      } else {
        code = "config";
      }
      SecureZeroMemory(message.data(), message.size());
      SecureZeroMemory(config.privateKey, sizeof(config.privateKey));
      SecureZeroMemory(config.presharedKey, sizeof(config.presharedKey));
      if (!ok) Log(L"up failed: %ls", Wide(why).c_str());
      reply = ok ? "ok" : "error " + code + " " + why;
    } else if (message == "stats") {
      DWORD64 rx = 0, tx = 0;
      Stats(&rx, &tx);
      reply = "stats " + std::to_string(rx) + " " + std::to_string(tx);
    } else if (message == "state") {
      reply = g_adapter ? "state on" : "state off";
    } else if (message == "down") {
      Down();
      WriteMessage(pipe, "ok");
      return 0;
    } else {
      reply = "error unknown";
    }
    if (!WriteMessage(pipe, reply)) break;
  }
  return 0;
}

std::wstring Arg(int argc, wchar_t** argv, const wchar_t* name) {
  for (int i = 1; i + 1 < argc; i++) {
    if (wcscmp(argv[i], name) == 0) return argv[i + 1];
  }
  return std::wstring();
}

bool PlainName(const std::wstring& s) {
  if (s.empty() || s.size() > 128) return false;
  for (wchar_t c : s) {
    if (!iswalnum(c) && c != L'-') return false;
  }
  return true;
}

}  // namespace

int WINAPI wWinMain(HINSTANCE instance, HINSTANCE previous, PWSTR commandLine, int show) {
  SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
  wchar_t temp[MAX_PATH + 1];
  DWORD tempLength = GetTempPathW(MAX_PATH + 1, temp);
  if (tempLength > 0 && tempLength <= MAX_PATH) {
    std::wstring logPath = std::wstring(temp) + L"uplink-vpn.log";
    g_log = _wfsopen(logPath.c_str(), L"w", _SH_DENYWR);
  }

  int argc = 0;
  wchar_t** argv = CommandLineToArgvW(GetCommandLineW(), &argc);
  if (!argv) return 2;
  std::wstring pipeName = Arg(argc, argv, L"--pipe");
  std::wstring tokenText = Arg(argc, argv, L"--token");
  std::wstring pidText = Arg(argc, argv, L"--app");
  LocalFree(argv);
  DWORD appPid = static_cast<DWORD>(wcstoul(pidText.c_str(), nullptr, 10));
  if (!PlainName(pipeName) || !PlainName(tokenText) || tokenText.size() < 32 || appPid == 0) {
    Log(L"started without the app's words");
    return 2;
  }
  std::string token;
  for (wchar_t c : tokenText) token.push_back(static_cast<char>(c));

  g_app = OpenProcess(SYNCHRONIZE, FALSE, appPid);
  if (!g_app) {
    Log(L"no app %lu", appPid);
    return 2;
  }
  WSADATA wsa;
  WSAStartup(MAKEWORD(2, 2), &wsa);

  HANDLE pipe = MakePipe(pipeName);
  if (pipe == INVALID_HANDLE_VALUE) {
    Log(L"pipe: %lu", GetLastError());
    return 2;
  }
  int code = 3;
  if (AwaitApp(pipe, appPid)) code = Serve(pipe, token);
  Down();
  DisconnectNamedPipe(pipe);
  CloseHandle(pipe);
  CloseHandle(g_app);
  WSACleanup();
  Log(L"ends (%d)", code);
  if (g_log) fclose(g_log);
  return code;
}
