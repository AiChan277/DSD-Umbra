// DSD Umbra — minimal self-registering test harness (no third-party dependency).
#pragma once

#include <cmath>
#include <cstdio>
#include <functional>
#include <string>
#include <vector>

namespace umbra::test {

struct Case {
    const char* name;
    std::function<void()> fn;
};

inline std::vector<Case>& registry() {
    static std::vector<Case> r;
    return r;
}

inline int& failures() {
    static int f = 0;
    return f;
}

struct Registrar {
    Registrar(const char* name, std::function<void()> fn) { registry().push_back({name, std::move(fn)}); }
};

inline void check(bool ok, const char* expr, const char* file, int line) {
    if (!ok) {
        std::fprintf(stderr, "%s:%d: CHECK failed: %s\n", file, line, expr);
        ++failures();
    }
}

}  // namespace umbra::test

#define UMBRA_CAT2(a, b) a##b
#define UMBRA_CAT(a, b) UMBRA_CAT2(a, b)
#define UMBRA_TEST(name)                                                              \
    static void name();                                                               \
    static const ::umbra::test::Registrar UMBRA_CAT(reg_, name){#name, &name};       \
    static void name()
#define CHECK(expr) ::umbra::test::check(static_cast<bool>(expr), #expr, __FILE__, __LINE__)
#define CHECK_NEAR(a, b, eps) CHECK(std::fabs(static_cast<double>(a) - static_cast<double>(b)) <= (eps))
