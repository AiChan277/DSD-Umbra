#include <cstdio>

#include "umbra_test.hpp"

int main() {
    for (const auto& c : umbra::test::registry()) {
        const int before = umbra::test::failures();
        c.fn();
        std::printf("[%s] %s\n", umbra::test::failures() == before ? " ok " : "FAIL", c.name);
    }
    std::printf("%zu tests, %d failed checks\n", umbra::test::registry().size(), umbra::test::failures());
    return umbra::test::failures() == 0 ? 0 : 1;
}
