# Test media

No binary media is committed. M2-01 adds a generator that writes the test media set into
`target/test-media/` with the FFmpeg CLI from vcpkg (sources `testsrc2` and `sine`): H.264 8-bit
4:2:0, HEVC 10-bit, ProRes 422 HQ 10-bit, DNxHR HQX, a PNG sequence and a WAV file, each with known
resolution, rate, frame count, colour tags and start timecode (`docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md`
section 13, VG-MED-001).
