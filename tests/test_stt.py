"""Тесты HTTP-клиента: multipart, ответы сервера, ошибки и ретраи."""

from __future__ import annotations

import http.server
import threading
import unittest

from whisper_station.config import Config
from whisper_station.recorder import pcm_to_wav
from whisper_station.stt import (
    SttError,
    ServerUnavailable,
    build_multipart,
    stream_audio,
    transcribe,
)

WAV = pcm_to_wav(b"\x00\x00" * 1600)


class _Handler(http.server.BaseHTTPRequestHandler):
    status = 200
    body = b'{"text": "\xd0\xbf\xd1\x80\xd0\xb8\xd0\xb2\xd0\xb5\xd1\x82"}'
    calls = 0

    def do_POST(self) -> None:  # noqa: N802 - API http.server
        type(self).calls += 1
        length = int(self.headers.get("Content-Length", "0"))
        self.rfile.read(length)
        self.send_response(type(self).status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(type(self).body)))
        self.end_headers()
        self.wfile.write(type(self).body)

    def log_message(self, *args: object) -> None:
        pass


class SttTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()
        cls.url = f"http://127.0.0.1:{cls.server.server_port}"

    @classmethod
    def tearDownClass(cls) -> None:
        cls.server.shutdown()
        cls.server.server_close()

    def setUp(self) -> None:
        _Handler.status = 200
        _Handler.body = b'{"text": "\xd0\xbf\xd1\x80\xd0\xb8\xd0\xb2\xd0\xb5\xd1\x82"}'
        _Handler.calls = 0

    def cfg(self) -> Config:
        return Config(server_url=self.url, language="ru")

    def test_transcribes_json(self) -> None:
        result = transcribe(WAV, self.cfg())
        self.assertEqual(result.text, "привет")
        self.assertGreaterEqual(result.elapsed_ms, 0)

    def test_plain_text_response(self) -> None:
        _Handler.body = "просто текст".encode()
        self.assertEqual(transcribe(WAV, self.cfg()).text, "просто текст")

    def test_empty_body_gives_empty_text(self) -> None:
        _Handler.body = b""
        self.assertEqual(transcribe(WAV, self.cfg()).text, "")

    def test_http_500_raises_stt_error(self) -> None:
        _Handler.status = 500
        _Handler.body = b"boom"
        with self.assertRaises(SttError) as ctx:
            transcribe(WAV, self.cfg())
        self.assertIn("500", str(ctx.exception))

    def test_5xx_is_retried_once(self) -> None:
        _Handler.status = 503
        with self.assertRaises(SttError):
            transcribe(WAV, self.cfg(), retries=1)
        self.assertEqual(_Handler.calls, 2)

    def test_4xx_is_not_retried(self) -> None:
        _Handler.status = 400
        with self.assertRaises(SttError):
            transcribe(WAV, self.cfg(), retries=1)
        self.assertEqual(_Handler.calls, 1)

    def test_non_loopback_is_refused(self) -> None:
        cfg = Config(server_url="http://example.com:8765")
        with self.assertRaises(SttError):
            transcribe(WAV, cfg)
        self.assertEqual(_Handler.calls, 0)

    def test_connection_refused_is_server_unavailable(self) -> None:
        cfg = Config(server_url="http://127.0.0.1:9")
        with self.assertRaises(ServerUnavailable):
            transcribe(WAV, cfg, retries=0)

    def test_stream_sends_raw_pcm_and_returns_text(self) -> None:
        captured: dict[str, object] = {}

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802 - API http.server
                length = int(self.headers.get("Content-Length", "0"))
                captured["path"] = self.path
                captured["body"] = self.rfile.read(length)
                captured["type"] = self.headers.get("Content-Type", "")
                payload = '{"text": "привет"}'.encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

            def log_message(self, *args: object) -> None:
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            url = f"http://127.0.0.1:{server.server_port}"
            cfg = Config(server_url=url, language="ru", dictionary_words=("K8s",))
            text = stream_audio(b"RIFF\x00\x01", cfg, "sess-1")
        finally:
            server.shutdown()
            server.server_close()
        self.assertEqual(text, "привет")
        self.assertIn("/v1/audio/stream?", captured["path"])
        self.assertIn("session=sess-1", captured["path"])
        self.assertIn("language=ru", captured["path"])
        self.assertIn("prompt=K8s", captured["path"])
        self.assertEqual(captured["body"], b"RIFF\x00\x01")
        self.assertEqual(captured["type"], "application/octet-stream")

    def test_stream_cancel_marks_request(self) -> None:
        captured: dict[str, object] = {}

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802 - API http.server
                length = int(self.headers.get("Content-Length", "0"))
                captured["path"] = self.path
                self.rfile.read(length)
                payload = b'{"text": ""}'
                self.send_response(200)
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

            def log_message(self, *args: object) -> None:
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            url = f"http://127.0.0.1:{server.server_port}"
            stream_audio(b"", Config(server_url=url), "sess-2", cancel=True)
        finally:
            server.shutdown()
            server.server_close()
        self.assertIn("cancel=1", captured["path"])
        self.assertNotIn("language=", captured["path"])


class MultipartTest(unittest.TestCase):
    def test_structure(self) -> None:
        body = build_multipart(
            {"language": "ru"},
            {"file": ("a.wav", b"RIFFdata", "audio/wav")},
            "BOUND",
        )
        self.assertIn(b"--BOUND\r\n", body)
        self.assertIn(b'name="language"', body)
        self.assertIn(b"ru", body)
        self.assertIn(b'filename="a.wav"', body)
        self.assertIn(b"Content-Type: audio/wav", body)
        self.assertIn(b"RIFFdata", body)
        self.assertTrue(body.endswith(b"--BOUND--\r\n"))

    def test_empty_parts(self) -> None:
        body = build_multipart({}, {}, "B")
        self.assertEqual(body, b"--B--\r\n")


if __name__ == "__main__":
    unittest.main()


class PromptTest(unittest.TestCase):
    def test_dictionary_prompt_limits(self) -> None:
        from whisper_station.stt import dictionary_prompt

        self.assertEqual(dictionary_prompt(()), "")
        self.assertEqual(dictionary_prompt((" K8s ", "")), "K8s")
        many = tuple(f"word{index}" for index in range(50))
        hint = dictionary_prompt(many)
        self.assertEqual(hint.count(","), 19)
        self.assertLessEqual(len(hint), 900)

    def test_prompt_sent_to_server(self) -> None:

        from whisper_station.server.multipart import parse

        captured: dict[str, object] = {}

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802 - API http.server
                length = int(self.headers.get("Content-Length", "0"))
                body = self.rfile.read(length)
                captured["body"] = body
                captured["type"] = self.headers.get("Content-Type", "")
                payload = b'{"text": "ok"}'
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

            def log_message(self, *args: object) -> None:
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            url = f"http://127.0.0.1:{server.server_port}"
            cfg = Config(
                server_url=url,
                language="ru",
                dictionary_words=("Kubernetes", "ChargeBee"),
            )
            transcribe(WAV, cfg)
        finally:
            server.shutdown()
            server.server_close()

        from whisper_station.server.multipart import boundary_of

        form = parse(captured["body"], boundary_of(captured["type"]))
        self.assertEqual(form.fields["prompt"], "Kubernetes, ChargeBee")
