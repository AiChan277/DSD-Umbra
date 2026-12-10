// DSD Umbra — common native status codes (mirrored by umbra_ffi::Status).
#pragma once

#include <cstdint>
#include <string>
#include <utility>

namespace umbra {

enum class Status : std::int32_t {
    Ok = 0,
    // Backend compiled out (UMBRA_WITH_* = OFF) or feature owned by a later milestone.
    // Every such path is listed in docs/STATUS.md (HR-09).
    Unsupported = 1,
    InvalidArgument = 2,
    IoError = 3,
    DecodeError = 4,
    EncodeError = 5,
    OutOfMemory = 6,
    Internal = 7,
};

constexpr const char* to_string(Status s) noexcept {
    switch (s) {
        case Status::Ok: return "ok";
        case Status::Unsupported: return "unsupported";
        case Status::InvalidArgument: return "invalid argument";
        case Status::IoError: return "i/o error";
        case Status::DecodeError: return "decode error";
        case Status::EncodeError: return "encode error";
        case Status::OutOfMemory: return "out of memory";
        case Status::Internal: return "internal error";
    }
    return "unknown";
}

// Minimal expected-like result (MSVC C++20 has no std::expected).
template <typename T>
struct Result {
    Status status{Status::Internal};
    T value{};
    std::string message;

    static Result ok(T v) { return Result{Status::Ok, std::move(v), {}}; }
    static Result fail(Status s, std::string msg) { return Result{s, T{}, std::move(msg)}; }
    [[nodiscard]] bool is_ok() const noexcept { return status == Status::Ok; }
};

}  // namespace umbra
