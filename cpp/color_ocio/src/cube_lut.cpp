// DSD Umbra — .cube LUT reader and evaluator (see cube_lut.hpp).
#include "umbra/cube_lut.hpp"

#include <algorithm>
#include <charconv>
#include <cmath>
#include <cstdio>
#include <sstream>

namespace umbra::color {
namespace {

std::string_view trim(std::string_view s) {
    while (!s.empty() && (s.front() == ' ' || s.front() == '\t' || s.front() == '\r')) s.remove_prefix(1);
    while (!s.empty() && (s.back() == ' ' || s.back() == '\t' || s.back() == '\r')) s.remove_suffix(1);
    return s;
}

bool parse_floats(std::string_view s, float* out, int n) {
    for (int i = 0; i < n; ++i) {
        s = trim(s);
        const char* b = s.data();
        const char* e = s.data() + s.size();
        auto [ptr, ec] = std::from_chars(b, e, out[i]);
        if (ec != std::errc{}) return false;
        s.remove_prefix(static_cast<std::size_t>(ptr - b));
    }
    return trim(s).empty();
}

bool parse_uint(std::string_view s, std::uint32_t& out) {
    s = trim(s);
    auto [ptr, ec] = std::from_chars(s.data(), s.data() + s.size(), out);
    return ec == std::errc{} && ptr == s.data() + s.size();
}

float normalize(float v, float lo, float hi) {
    const float d = hi - lo;
    return d > 0.f ? (v - lo) / d : 0.f;
}

Rgb lerp(const Rgb& a, const Rgb& b, float t) {
    return {a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t};
}

}  // namespace

Result<CubeLut> parse_cube(std::string_view text) {
    CubeLut lut;
    std::vector<Rgb> data;
    bool in_data = false;
    std::size_t line_no = 0;
    while (!text.empty()) {
        const std::size_t nl = text.find('\n');
        std::string_view line = trim(text.substr(0, nl));
        text.remove_prefix(nl == std::string_view::npos ? text.size() : nl + 1);
        ++line_no;
        if (line.empty() || line.front() == '#') continue;
        const auto err = [&](const char* what) {
            return Result<CubeLut>::fail(Status::DecodeError, "line " + std::to_string(line_no) + ": " + what);
        };
        const bool numeric = (line.front() >= '0' && line.front() <= '9') || line.front() == '-' ||
                             line.front() == '+' || line.front() == '.';
        if (numeric) {
            Rgb v{};
            if (!parse_floats(line, v.data(), 3)) return err("expected three numbers");
            data.push_back(v);
            in_data = true;
            continue;
        }
        if (in_data) return err("keyword after table data");
        const std::size_t sp = line.find_first_of(" \t");
        const std::string_view key = line.substr(0, sp);
        const std::string_view rest = sp == std::string_view::npos ? std::string_view{} : line.substr(sp + 1);
        if (key == "TITLE") {
            std::string_view t = trim(rest);
            if (t.size() >= 2 && t.front() == '"' && t.back() == '"') t = t.substr(1, t.size() - 2);
            lut.title = std::string(t);
        } else if (key == "LUT_1D_SIZE") {
            if (!parse_uint(rest, lut.size_1d) || lut.size_1d < 2 || lut.size_1d > 65536) return err("bad LUT_1D_SIZE");
        } else if (key == "LUT_3D_SIZE") {
            if (!parse_uint(rest, lut.size_3d) || lut.size_3d < 2 || lut.size_3d > 256) return err("bad LUT_3D_SIZE");
        } else if (key == "DOMAIN_MIN") {
            Rgb v{};
            if (!parse_floats(rest, v.data(), 3)) return err("bad DOMAIN_MIN");
            lut.domain_min_1d = lut.domain_min_3d = v;
        } else if (key == "DOMAIN_MAX") {
            Rgb v{};
            if (!parse_floats(rest, v.data(), 3)) return err("bad DOMAIN_MAX");
            lut.domain_max_1d = lut.domain_max_3d = v;
        } else if (key == "LUT_1D_INPUT_RANGE" || key == "LUT_3D_INPUT_RANGE") {
            float r[2]{};
            if (!parse_floats(rest, r, 2)) return err("bad INPUT_RANGE");
            Rgb lo{r[0], r[0], r[0]};
            Rgb hi{r[1], r[1], r[1]};
            if (key == "LUT_1D_INPUT_RANGE") {
                lut.domain_min_1d = lo;
                lut.domain_max_1d = hi;
            } else {
                lut.domain_min_3d = lo;
                lut.domain_max_3d = hi;
            }
        } else {
            return err("unknown keyword");
        }
    }
    const std::size_t n1 = lut.size_1d;
    const std::size_t n3 = static_cast<std::size_t>(lut.size_3d) * lut.size_3d * lut.size_3d;
    if (n1 == 0 && n3 == 0) return Result<CubeLut>::fail(Status::DecodeError, "no LUT_1D_SIZE or LUT_3D_SIZE");
    if (data.size() != n1 + n3) {
        return Result<CubeLut>::fail(Status::DecodeError, "expected " + std::to_string(n1 + n3) +
                                                              " table rows, found " + std::to_string(data.size()));
    }
    lut.table_1d.assign(data.begin(), data.begin() + static_cast<std::ptrdiff_t>(n1));
    lut.table_3d.assign(data.begin() + static_cast<std::ptrdiff_t>(n1), data.end());
    return Result<CubeLut>::ok(std::move(lut));
}

Rgb CubeLut::apply(Rgb in, Interp3d mode) const noexcept {
    Rgb c = in;
    if (has_1d()) {
        const float last = static_cast<float>(size_1d - 1);
        for (int ch = 0; ch < 3; ++ch) {
            const float x = std::clamp(normalize(c[ch], domain_min_1d[ch], domain_max_1d[ch]), 0.f, 1.f) * last;
            const auto i0 = static_cast<std::uint32_t>(std::floor(x));
            const std::uint32_t i1 = std::min(i0 + 1, size_1d - 1);
            const float t = x - static_cast<float>(i0);
            c[ch] = table_1d[i0][ch] + (table_1d[i1][ch] - table_1d[i0][ch]) * t;
        }
    }
    if (!has_3d()) return c;

    const std::uint32_t n = size_3d;
    const float last = static_cast<float>(n - 1);
    float p[3];
    std::uint32_t i0[3];
    std::uint32_t i1[3];
    float f[3];
    for (int ch = 0; ch < 3; ++ch) {
        p[ch] = std::clamp(normalize(c[ch], domain_min_3d[ch], domain_max_3d[ch]), 0.f, 1.f) * last;
        i0[ch] = std::min(static_cast<std::uint32_t>(std::floor(p[ch])), n - 2);
        i1[ch] = i0[ch] + 1;
        f[ch] = p[ch] - static_cast<float>(i0[ch]);
    }
    const auto at = [&](std::uint32_t r, std::uint32_t g, std::uint32_t b) -> const Rgb& {
        return table_3d[r + g * n + b * n * n];
    };
    const float fr = f[0], fg = f[1], fb = f[2];
    const Rgb& c000 = at(i0[0], i0[1], i0[2]);
    const Rgb& c111 = at(i1[0], i1[1], i1[2]);

    if (mode == Interp3d::Trilinear) {
        const Rgb c00 = lerp(c000, at(i1[0], i0[1], i0[2]), fr);
        const Rgb c10 = lerp(at(i0[0], i1[1], i0[2]), at(i1[0], i1[1], i0[2]), fr);
        const Rgb c01 = lerp(at(i0[0], i0[1], i1[2]), at(i1[0], i0[1], i1[2]), fr);
        const Rgb c11 = lerp(at(i0[0], i1[1], i1[2]), c111, fr);
        return lerp(lerp(c00, c10, fg), lerp(c01, c11, fg), fb);
    }

    // Tetrahedral: pick the tetrahedron containing (fr, fg, fb) by ordering the fractions.
    Rgb out{};
    for (int ch = 0; ch < 3; ++ch) {
        const float a = c000[ch];
        const float h = c111[ch];
        float v = 0.f;
        if (fr > fg) {
            if (fg > fb) {  // r > g > b
                const float b1 = at(i1[0], i0[1], i0[2])[ch], b2 = at(i1[0], i1[1], i0[2])[ch];
                v = a + fr * (b1 - a) + fg * (b2 - b1) + fb * (h - b2);
            } else if (fr > fb) {  // r > b >= g
                const float b1 = at(i1[0], i0[1], i0[2])[ch], b2 = at(i1[0], i0[1], i1[2])[ch];
                v = a + fr * (b1 - a) + fb * (b2 - b1) + fg * (h - b2);
            } else {  // b >= r > g
                const float b1 = at(i0[0], i0[1], i1[2])[ch], b2 = at(i1[0], i0[1], i1[2])[ch];
                v = a + fb * (b1 - a) + fr * (b2 - b1) + fg * (h - b2);
            }
        } else {
            if (fb > fg) {  // b > g >= r
                const float b1 = at(i0[0], i0[1], i1[2])[ch], b2 = at(i0[0], i1[1], i1[2])[ch];
                v = a + fb * (b1 - a) + fg * (b2 - b1) + fr * (h - b2);
            } else if (fb > fr) {  // g >= b > r
                const float b1 = at(i0[0], i1[1], i0[2])[ch], b2 = at(i0[0], i1[1], i1[2])[ch];
                v = a + fg * (b1 - a) + fb * (b2 - b1) + fr * (h - b2);
            } else {  // g >= r >= b
                const float b1 = at(i0[0], i1[1], i0[2])[ch], b2 = at(i1[0], i1[1], i0[2])[ch];
                v = a + fg * (b1 - a) + fr * (b2 - b1) + fb * (h - b2);
            }
        }
        out[ch] = v;
    }
    return out;
}

std::string write_cube(const CubeLut& lut) {
    std::ostringstream o;
    o.setf(std::ios::fixed);
    o.precision(6);
    if (!lut.title.empty()) o << "TITLE \"" << lut.title << "\"\n";
    if (lut.has_1d()) {
        o << "LUT_1D_SIZE " << lut.size_1d << "\n";
        o << "LUT_1D_INPUT_RANGE " << lut.domain_min_1d[0] << ' ' << lut.domain_max_1d[0] << "\n";
    }
    if (lut.has_3d()) {
        o << "LUT_3D_SIZE " << lut.size_3d << "\n";
        o << "LUT_3D_INPUT_RANGE " << lut.domain_min_3d[0] << ' ' << lut.domain_max_3d[0] << "\n";
    }
    for (const Rgb& v : lut.table_1d) o << v[0] << ' ' << v[1] << ' ' << v[2] << "\n";
    for (const Rgb& v : lut.table_3d) o << v[0] << ' ' << v[1] << ' ' << v[2] << "\n";
    return o.str();
}

}  // namespace umbra::color
