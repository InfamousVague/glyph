// The built-in VPN on Windows (Matt, 2026-12-08: a VPN in the app, its exits the official relays): lib/vpn/tunnel.dart's
// channel, as Android's VpnTunnel.kt and the Mac's VpnChannel.swift answer it.
//
// A network adapter takes an administrator to make, and Uplink runs as the person, so the tunnel is kept by a helper,
// uplink-vpn.exe (windows/vpn/uplink_vpn.cpp), beside the app with WireGuardNT's wireguard.dll. `up` starts it with
// Windows' "run as administrator" (one UAC prompt each time the VPN is turned on; the app keeps no service running),
// with a pipe name, a random secret and this process's id on its command line. The helper makes that pipe for this
// user alone and lets in only this process, which must say the secret first; this side checks in turn that the pipe
// is the helper's. The config goes over the pipe, never the command line. The helper takes the tunnel down when told
// to, when the pipe breaks, or when this process ends.
//
// The `ghost/vpn` channel:
// - `prepare` → true where the helper and wireguard.dll are beside the app; FlutterError `not_offered` where they are
//   not (or on an ARM computer, where this x64 build's driver can't run).
// - `up` {config, name} → nothing; FlutterError `permission` where the person said no to the UAC prompt, `start`
//   where the helper could not be started or reached, or the helper's own code where the tunnel could not be made.
// - `down`, `state` → 'off' | 'connecting' | 'on' | 'error', `stats` → {rx, tx} bytes (null with no tunnel).
// The `ghost/vpn/state` event channel says the state each time it changes, and once when listened to. The helper
// ending by itself while the tunnel was wanted says 'error'.
#include "vpn_channel.h"

#include <flutter/encodable_value.h>
#include <flutter/event_channel.h>
#include <flutter/event_stream_handler_functions.h>
#include <flutter/method_channel.h>
#include <flutter/standard_method_codec.h>
#include <bcrypt.h>
#include <objbase.h>
#include <shellapi.h>

#include <cstdlib>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#include "main_thread.h"

namespace {

using flutter::EncodableMap;
using flutter::EncodableValue;
using Result = std::shared_ptr<flutter::MethodResult<EncodableValue>>;

std::unique_ptr<flutter::MethodChannel<EncodableValue>> g_channel;
std::unique_ptr<flutter::EventChannel<EncodableValue>> g_events;
// The app's thread alone.
std::unique_ptr<flutter::EventSink<EncodableValue>> g_sink;
HWND g_window = nullptr;

// One exchange with the helper at a time, start to answer; taken before g_lock where both are.
std::mutex g_io;
std::mutex g_lock;
HANDLE g_helper = nullptr;
HANDLE g_pipe = INVALID_HANDLE_VALUE;
std::string g_state = "off";
// Moves on with each helper let go, so a watcher of an earlier one says nothing.
unsigned g_generation = 0;

constexpr DWORD kReplyMost = 64 * 1024;

// The state, from any thread: kept, and said on the app's thread.
void Say(const std::string& state) {
  {
    std::lock_guard<std::mutex> hold(g_lock);
    if (g_state == state) return;
    g_state = state;
  }
  RunOnMain([state] {
    if (g_sink) g_sink->Success(EncodableValue(state));
  });
}

std::wstring Wide(const std::string& s) {
  if (s.empty()) return std::wstring();
  int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
  std::wstring w(static_cast<size_t>(n), L'\0');
  MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), w.data(), n);
  return w;
}

std::wstring BesideApp(const wchar_t* name) {
  wchar_t path[MAX_PATH * 2];
  DWORD n = GetModuleFileNameW(nullptr, path, MAX_PATH * 2);
  if (n == 0 || n >= MAX_PATH * 2) return std::wstring();
  std::wstring dir(path, n);
  return dir.substr(0, dir.find_last_of(L"\\/") + 1) + name;
}

bool Exists(const std::wstring& path) {
  DWORD a = GetFileAttributesW(path.c_str());
  return a != INVALID_FILE_ATTRIBUTES && !(a & FILE_ATTRIBUTE_DIRECTORY);
}

// Whether this build can run the tunnel here: the helper and the driver beside it, and (an x64 build) not on an ARM
// computer, whose kernel takes only an ARM driver.
bool Offered() {
  if (!Exists(BesideApp(L"uplink-vpn.exe")) || !Exists(BesideApp(L"wireguard.dll"))) return false;
#if defined(_M_X64)
  using IsWow64Process2Func = BOOL(WINAPI*)(HANDLE, USHORT*, USHORT*);
  auto isWow64Process2 = reinterpret_cast<IsWow64Process2Func>(
      GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "IsWow64Process2"));
  USHORT process = 0, native = 0;
  if (isWow64Process2 && isWow64Process2(GetCurrentProcess(), &process, &native) &&
      native == IMAGE_FILE_MACHINE_ARM64) {
    return false;
  }
#endif
  return true;
}

std::string RandomHex(size_t bytes) {
  std::vector<unsigned char> random(bytes);
  if (BCryptGenRandom(nullptr, random.data(), static_cast<ULONG>(bytes), BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0) {
    return std::string();
  }
  static const char kHex[] = "0123456789abcdef";
  std::string out;
  for (unsigned char b : random) {
    out.push_back(kHex[b >> 4]);
    out.push_back(kHex[b & 15]);
  }
  return out;
}

// [request] to the helper and its whole reply; false where the pipe broke.
bool Transact(HANDLE pipe, const std::string& request, std::string* reply) {
  reply->clear();
  std::vector<char> buffer(kReplyMost);
  DWORD got = 0;
  BOOL done = TransactNamedPipe(pipe, const_cast<char*>(request.data()), static_cast<DWORD>(request.size()),
                                buffer.data(), kReplyMost, &got, nullptr);
  reply->append(buffer.data(), got);
  while (!done && GetLastError() == ERROR_MORE_DATA && reply->size() < kReplyMost * 4) {
    got = 0;
    done = ReadFile(pipe, buffer.data(), kReplyMost, &got, nullptr);
    reply->append(buffer.data(), got);
  }
  return done != FALSE;
}

struct Problem {
  std::string code, words;
};

// The helper ending by itself: the tunnel is gone. Said only where it was this helper still wanted.
void Watch(HANDLE process, unsigned generation) {
  std::thread([process, generation] {
    WaitForSingleObject(process, INFINITE);
    CloseHandle(process);
    std::lock_guard<std::mutex> io(g_io);
    bool gone = false;
    {
      std::lock_guard<std::mutex> hold(g_lock);
      if (generation == g_generation && g_helper) {
        gone = true;
        if (g_pipe != INVALID_HANDLE_VALUE) CloseHandle(g_pipe);
        g_pipe = INVALID_HANDLE_VALUE;
        CloseHandle(g_helper);
        g_helper = nullptr;
        g_generation++;
      }
    }
    if (gone) Say("error");
  }).detach();
}

// Starts the helper as administrator and opens its pipe; g_io held.
Problem Start() {
  std::wstring helper = BesideApp(L"uplink-vpn.exe");
  std::string name = "uplink-vpn-" + RandomHex(16), token = RandomHex(32);
  if (name.size() < 20 || token.empty()) return {"start", "no randomness"};
  std::wstring params = L"--pipe " + Wide(name) + L" --token " + Wide(token) + L" --app " +
                        std::to_wstring(GetCurrentProcessId());

  HRESULT co = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
  SHELLEXECUTEINFOW info = {};
  info.cbSize = sizeof(info);
  info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
  info.hwnd = g_window;
  info.lpVerb = L"runas";
  info.lpFile = helper.c_str();
  info.lpParameters = params.c_str();
  info.nShow = SW_HIDE;
  BOOL started = ShellExecuteExW(&info);
  DWORD error = GetLastError();
  if (SUCCEEDED(co)) CoUninitialize();
  if (!started) {
    if (error == ERROR_CANCELLED) return {"permission", "the administrator prompt was declined"};
    return {"start", "the helper did not start (" + std::to_string(error) + ")"};
  }
  if (!info.hProcess) return {"start", "the helper has no process"};

  // Its pipe, once it has made it: twenty seconds at most, and none once it has ended.
  std::wstring path = L"\\\\.\\pipe\\" + Wide(name);
  HANDLE pipe = INVALID_HANDLE_VALUE;
  for (int tries = 0; tries < 200 && pipe == INVALID_HANDLE_VALUE; tries++) {
    pipe = CreateFileW(path.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr, OPEN_EXISTING,
                       SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, nullptr);
    if (pipe != INVALID_HANDLE_VALUE) break;
    if (GetLastError() == ERROR_PIPE_BUSY) {
      WaitNamedPipeW(path.c_str(), 100);
    } else if (WaitForSingleObject(info.hProcess, 100) == WAIT_OBJECT_0) {
      break;
    }
  }
  if (pipe == INVALID_HANDLE_VALUE) {
    CloseHandle(info.hProcess);
    return {"start", "the helper could not be reached"};
  }
  // The pipe must be the helper's own, not another's of the same name.
  ULONG server = 0;
  DWORD mode = PIPE_READMODE_MESSAGE;
  std::string reply;
  if (!GetNamedPipeServerProcessId(pipe, &server) || server != GetProcessId(info.hProcess) ||
      !SetNamedPipeHandleState(pipe, &mode, nullptr, nullptr) || !Transact(pipe, "hello " + token, &reply) ||
      reply != "ok") {
    CloseHandle(pipe);
    CloseHandle(info.hProcess);
    return {"start", "the helper did not answer"};
  }

  HANDLE watched = nullptr;
  DuplicateHandle(GetCurrentProcess(), info.hProcess, GetCurrentProcess(), &watched, SYNCHRONIZE, FALSE, 0);
  unsigned generation;
  {
    std::lock_guard<std::mutex> hold(g_lock);
    g_helper = info.hProcess;
    g_pipe = pipe;
    generation = g_generation;
  }
  if (watched) Watch(watched, generation);
  return {};
}

// Lets the helper go: told to take the tunnel down, then waited for a moment. g_io held.
void Stop() {
  HANDLE pipe, helper;
  {
    std::lock_guard<std::mutex> hold(g_lock);
    pipe = g_pipe;
    helper = g_helper;
    g_pipe = INVALID_HANDLE_VALUE;
    g_helper = nullptr;
    g_generation++;
  }
  if (pipe != INVALID_HANDLE_VALUE) {
    std::string reply;
    Transact(pipe, "down", &reply);
    CloseHandle(pipe);
  }
  if (helper) {
    WaitForSingleObject(helper, 5000);
    CloseHandle(helper);
  }
}

HANDLE CurrentPipe() {
  std::lock_guard<std::mutex> hold(g_lock);
  return g_pipe;
}

void Up(std::string config, Result result) {
  std::thread([config = std::move(config), result]() mutable {
    Problem problem;
    {
      std::lock_guard<std::mutex> io(g_io);
      if (CurrentPipe() == INVALID_HANDLE_VALUE) {
        Say("connecting");
        problem = Start();
      }
      if (problem.code.empty()) {
        std::string reply;
        bool sent = Transact(CurrentPipe(), "up\n" + config, &reply);
        SecureZeroMemory(config.data(), config.size());
        if (!sent) {
          problem = {"start", "the helper went"};
        } else if (reply != "ok") {
          // "error <code> <words>"
          std::string rest = reply.rfind("error ", 0) == 0 ? reply.substr(6) : reply;
          size_t space = rest.find(' ');
          problem = {space == std::string::npos ? rest : rest.substr(0, space),
                     space == std::string::npos ? std::string() : rest.substr(space + 1)};
          if (problem.code.empty()) problem.code = "tunnel";
        }
      }
      if (!problem.code.empty()) Stop();
    }
    if (problem.code.empty()) {
      Say("on");
    } else {
      // Declined: as it was. Anything else: the tunnel failed.
      Say(problem.code == "permission" ? "off" : "error");
    }
    RunOnMain([result, problem] {
      if (problem.code.empty()) {
        result->Success();
      } else {
        result->Error(problem.code, problem.words);
      }
    });
  }).detach();
}

void Down(Result result) {
  std::thread([result] {
    {
      std::lock_guard<std::mutex> io(g_io);
      Stop();
    }
    Say("off");
    RunOnMain([result] { result->Success(); });
  }).detach();
}

void Stats(Result result) {
  std::thread([result] {
    bool known = false;
    unsigned long long rx = 0, tx = 0;
    {
      std::lock_guard<std::mutex> io(g_io);
      HANDLE pipe = CurrentPipe();
      std::string reply;
      if (pipe != INVALID_HANDLE_VALUE && Transact(pipe, "stats", &reply) && reply.rfind("stats ", 0) == 0) {
        char* end = nullptr;
        rx = std::strtoull(reply.c_str() + 6, &end, 10);
        tx = std::strtoull(end, nullptr, 10);
        known = true;
      }
    }
    RunOnMain([result, known, rx, tx] {
      if (!known) return result->Success();
      result->Success(EncodableValue(EncodableMap{
          {EncodableValue("rx"), EncodableValue(static_cast<int64_t>(rx))},
          {EncodableValue("tx"), EncodableValue(static_cast<int64_t>(tx))},
      }));
    });
  }).detach();
}

}  // namespace

void RegisterVpn(flutter::BinaryMessenger* messenger, HWND window) {
  MainThreadInit();
  g_window = window;
  g_channel = std::make_unique<flutter::MethodChannel<EncodableValue>>(messenger, "ghost/vpn",
                                                                       &flutter::StandardMethodCodec::GetInstance());
  g_channel->SetMethodCallHandler([](const flutter::MethodCall<EncodableValue>& call,
                                     std::unique_ptr<flutter::MethodResult<EncodableValue>> result) {
    const std::string& m = call.method_name();
    if (m == "prepare") {
      if (Offered()) {
        result->Success(EncodableValue(true));
      } else {
        result->Error("not_offered", "this build has no tunnel here");
      }
    } else if (m == "up") {
      const auto* args = std::get_if<EncodableMap>(call.arguments());
      const std::string* config = nullptr;
      if (args) {
        auto found = args->find(EncodableValue("config"));
        if (found != args->end()) config = std::get_if<std::string>(&found->second);
      }
      if (!config || config->empty()) return result->Error("args", "up needs config");
      if (!Offered()) return result->Error("not_offered", "this build has no tunnel here");
      Up(*config, Result(result.release()));
    } else if (m == "down") {
      Down(Result(result.release()));
    } else if (m == "state") {
      std::lock_guard<std::mutex> hold(g_lock);
      result->Success(EncodableValue(g_state));
    } else if (m == "stats") {
      Stats(Result(result.release()));
    } else {
      result->NotImplemented();
    }
  });

  g_events = std::make_unique<flutter::EventChannel<EncodableValue>>(messenger, "ghost/vpn/state",
                                                                     &flutter::StandardMethodCodec::GetInstance());
  g_events->SetStreamHandler(std::make_unique<flutter::StreamHandlerFunctions<EncodableValue>>(
      [](const EncodableValue* arguments, std::unique_ptr<flutter::EventSink<EncodableValue>>&& events)
          -> std::unique_ptr<flutter::StreamHandlerError<EncodableValue>> {
        g_sink = std::move(events);
        std::string now;
        {
          std::lock_guard<std::mutex> hold(g_lock);
          now = g_state;
        }
        g_sink->Success(EncodableValue(now));
        return nullptr;
      },
      [](const EncodableValue* arguments) -> std::unique_ptr<flutter::StreamHandlerError<EncodableValue>> {
        g_sink.reset();
        return nullptr;
      }));
}

void ShutdownVpn() {
  g_sink.reset();
  if (g_events) g_events->SetStreamHandler(nullptr);
  if (g_channel) g_channel->SetMethodCallHandler(nullptr);
  // The pipe closed, the helper takes the tunnel down and ends. Where an exchange is under way, this process's own end
  // closes it as well.
  std::unique_lock<std::mutex> io(g_io, std::try_to_lock);
  if (!io.owns_lock()) return;
  std::lock_guard<std::mutex> hold(g_lock);
  if (g_pipe != INVALID_HANDLE_VALUE) CloseHandle(g_pipe);
  g_pipe = INVALID_HANDLE_VALUE;
  if (g_helper) CloseHandle(g_helper);
  g_helper = nullptr;
  g_generation++;
}
