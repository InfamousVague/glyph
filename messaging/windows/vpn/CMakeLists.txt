# uplink-vpn.exe, the VPN's helper (uplink_vpn.cpp says what it does): run as administrator by the app, beside it with
# WireGuardNT's wireguard.dll (../wireguard-nt, as download.wireguard.com gives it), both installed next to the app by
# ../CMakeLists.txt.
#
# ../wireguard-nt is WireGuardNT 1.1 as https://download.wireguard.com/wireguard-nt/wireguard-nt-1.1.zip has it
# (2026-12-08; zip SHA-256 dceb30a9bc4be48cce0f74160fc88a585a2c2627366e8f846fc6658f9038dace, the site lists no hashes):
# bin/amd64 and bin/arm64's wireguard.dll, each Authenticode-signed by WireGuard LLC, include/wireguard.h and
# LICENSE.txt, unchanged. To update: the newer zip, the same four files, and nothing else of it.
cmake_minimum_required(VERSION 3.14)
project(uplink_vpn LANGUAGES CXX)

add_executable(uplink_vpn WIN32 "uplink_vpn.cpp")
set_target_properties(uplink_vpn PROPERTIES OUTPUT_NAME "uplink-vpn")
apply_standard_settings(uplink_vpn)
target_compile_definitions(uplink_vpn PRIVATE "NOMINMAX" "WIN32_LEAN_AND_MEAN" "_CRT_SECURE_NO_WARNINGS")
target_include_directories(uplink_vpn PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/../wireguard-nt/include")
target_link_libraries(uplink_vpn PRIVATE "iphlpapi.lib" "ws2_32.lib" "crypt32.lib" "wintrust.lib" "advapi32.lib" "shell32.lib")
# Windows asks for an administrator before it starts, whoever starts it.
target_link_options(uplink_vpn PRIVATE "/MANIFESTUAC:level='requireAdministrator'")

# The architecture's wireguard.dll, for ../CMakeLists.txt to install beside the app.
if(FLUTTER_TARGET_PLATFORM STREQUAL "windows-arm64")
  set(WIREGUARD_ARCH "arm64")
else()
  set(WIREGUARD_ARCH "amd64")
endif()
set(WIREGUARD_DLL "${CMAKE_CURRENT_SOURCE_DIR}/../wireguard-nt/bin/${WIREGUARD_ARCH}/wireguard.dll" PARENT_SCOPE)
set(WIREGUARD_LICENSE "${CMAKE_CURRENT_SOURCE_DIR}/../wireguard-nt/LICENSE.txt" PARENT_SCOPE)
