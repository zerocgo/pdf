### pdf

[![CI](https://github.com/zerocgo/pdf/actions/workflows/ci.yml/badge.svg)](https://github.com/zerocgo/pdf/actions/workflows/ci.yml)
[![Go Reference](https://pkg.go.dev/badge/github.com/zerocgo/pdf.svg)](https://pkg.go.dev/github.com/zerocgo/pdf)

Zero-`cgo` Go bindings for [`hayro`](https://github.com/LaurenzV/hayro) powered by [`scarf`](https://github.com/ekesti/scarf).

Inspects and rasterizes PDF documents to premultiplied RGBA8 buffers, `*image.RGBA`, or PNG with `CGO_ENABLED=0` across 64-bit `linux`, `darwin`, and `windows` (`amd64` and `arm64`).

#### Usage

```sh
go get github.com/zerocgo/pdf
```

```go
doc, err := pdf.DocumentOpen(pdfBytes)
if err != nil {
	log.Fatal(err)
}
defer doc.Close()

bg := uint32(0xffffffff)
for page := uint(0); page < doc.PageCount(); page++ {
	img, err := doc.RenderPageImage(page, pdf.RenderOptions{
		ScaleX:         2,
		ScaleY:         2,
		BackgroundRgba: &bg,
	})
	if err != nil {
		log.Fatal(err)
	}
	_ = img
}
```

For zero-copy GPU texture uploads, call `doc.RenderPageRgba(page, opts)` to receive a `*runtime.OwnedBytes` view backed by Rust memory, `doc.RenderPageRgbaInto(page, opts, dst)` to rasterize directly into a caller-allocated slice, or `doc.RenderPagePng(page, opts)` to encode a page directly to PNG. Password-protected documents can be opened with `pdf.DocumentOpenWithPassword(pdfBytes, password)`.

### License

[MIT](LICENSE). Made by [Ray](https://github.com/so1ve) & [Ekesti Labs](https://github.com/ekesti) with ♥️
