// Backend availability must be reported honestly: when a backend is compiled
// out, every entry point returns Status::Unsupported (HR-09, docs/STATUS.md).
#include "umbra/media_io.hpp"
#include "umbra/model_3d.hpp"
#include "umbra_test.hpp"

UMBRA_TEST(media_backend_reports_state) {
    const auto info = umbra::media::backend_info();
    const auto r = umbra::media::probe("this-file-does-not-exist.mov");
    CHECK(!r.is_ok());
    if (!info.ffmpeg_enabled) {
        CHECK(r.status == umbra::Status::Unsupported);
        CHECK(info.hw_decoders.empty());
    } else {
        CHECK(r.status == umbra::Status::IoError);
        CHECK(!info.ffmpeg_version.empty());
        CHECK(!info.configure_line.empty());
        // ADR-0005: FFmpeg must always be built LGPL-only without --enable-gpl or --enable-nonfree.
        CHECK(info.configure_line.find("--enable-gpl") == std::string::npos);
        CHECK(info.configure_line.find("--enable-nonfree") == std::string::npos);
    }
}

UMBRA_TEST(media_reader_and_pool_report_state) {
    const auto info = umbra::media::backend_info();
    umbra::media::ReaderPool pool(4, 8);
    CHECK(pool.stats().max_per_item == 4);
    auto lease = pool.try_acquire("this-file-does-not-exist.mov");
    CHECK(!lease.is_ok());
    umbra::media::DecodeOptions opts;
    opts.preference = umbra::media::DecodePreference::PreferD3D12VA;
    opts.force_hw_failure_after_frames = 2;
    auto reader = umbra::media::VideoReader::open("this-file-does-not-exist.mov", opts);
    CHECK(!reader.is_ok());
    if (!info.ffmpeg_enabled) {
        CHECK(lease.status == umbra::Status::Unsupported);
        CHECK(reader.status == umbra::Status::Unsupported);
    } else {
        CHECK(lease.status == umbra::Status::IoError);
        CHECK(reader.status == umbra::Status::IoError);
    }
    auto areader = umbra::media::AudioReader::open("this-file-does-not-exist.wav");
    CHECK(!areader.is_ok());
    if (!info.ffmpeg_enabled) {
        CHECK(areader.status == umbra::Status::Unsupported);
    } else {
        CHECK(areader.status == umbra::Status::IoError);
    }
    umbra::media::ProxyTranscodeOptions popts;
    popts.source_path = "this-file-does-not-exist.mov";
    popts.output_path = "this-out-proxy.mov";
    auto ptx = umbra::media::transcode_proxy(popts);
    CHECK(!ptx.is_ok());
    if (!info.ffmpeg_enabled) {
        CHECK(ptx.status == umbra::Status::Unsupported);
    } else {
        CHECK(ptx.status == umbra::Status::IoError);
    }
    umbra::media::EncodeJobSpec wspec;
    wspec.output_path = "this-encode-test.mov";
    wspec.forced_encoder_name = "nonexistent_hw_encoder";
    auto writer = umbra::media::MediaWriter::open(wspec);
    CHECK(!writer.is_ok());
    CHECK(writer.status == umbra::Status::Unsupported);

    umbra::media::AdapterProbeTarget probe_target;
    probe_target.name = "WARP Test Adapter";
    probe_target.is_warp = true;
    auto probe_res = umbra::media::probe_adapter_codecs(probe_target);
    if (!info.ffmpeg_enabled) {
        CHECK(!probe_res.is_ok());
        CHECK(probe_res.status == umbra::Status::Unsupported);
    } else {
        CHECK(probe_res.is_ok());
        CHECK(!probe_res.value.entries.empty());
    }
}

UMBRA_TEST(model_backend_reports_state) {
    const auto info = umbra::model3d::backend_info();
    const auto r = umbra::model3d::import_model("this-file-does-not-exist.glb");
    CHECK(!r.is_ok());
    if (!info.assimp_enabled) {
        CHECK(r.status == umbra::Status::Unsupported);
    }
}
