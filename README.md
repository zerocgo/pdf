### pdf

[![CI](https://github.com/zerocgo/pdf/actions/workflows/ci.yml/badge.svg)](https://github.com/zerocgo/pdf/actions/workflows/ci.yml)
[![Go Reference](https://pkg.go.dev/badge/github.com/zerocgo/pdf.svg)](https://pkg.go.dev/github.com/zerocgo/pdf)

Zero-`cgo` Go bindings for [`hayro`](https://github.com/LaurenzV/hayro) powered by [`scarf`](https://github.com/ekesti/scarf).

Inspects PDF metadata, page dimensions, page rotations, extracts page text, and rasterizes pages synchronously or asynchronously (`context.Context`) to premultiplied RGBA8 buffers, `*image.RGBA`, or PNG with `CGO_ENABLED=0` across 64-bit `linux`, `darwin`, and `windows` (`amd64` and `arm64`).

#### Usage

```sh
go get github.com/zerocgo/pdf
```

```go
doc, err := pdf.DocumentOpenReader(file)
if err != nil {
	log.Fatal(err)
}
defer doc.Close()

info := doc.Info()
fmt.Printf("pages=%d title=%v\n", info.PageCount, info.Title)

bg := uint32(0xffffffff)
for page := uint(0); page < doc.PageCount(); page++ {
	rot, err := doc.PageRotation(page)
	if err != nil {
		log.Fatal(err)
	}
	text, err := doc.ExtractPageText(page)
	if err != nil {
		log.Fatal(err)
	}
	img, err := doc.RenderPageImage(page, pdf.RenderOptions{
		ScaleX:         2,
		ScaleY:         2,
		BackgroundRgba: &bg,
	})
	if err != nil {
		log.Fatal(err)
	}
	_, _, _ = rot, text, img
}
```

#### Additional APIs

- **Password-protected documents**: `pdf.DocumentOpenWithPassword(pdfBytes, password)` and `pdf.DocumentOpenReaderWithPassword(r, password)`.
- **Zero-copy & direct rendering**: `doc.RenderPageRgba(page, opts)` returns a `*runtime.OwnedBytes` view backed by Rust memory, `doc.RenderPageRgbaInto(page, opts, dst)` rasterizes directly into a caller-allocated slice, and `doc.RenderPagePng(page, opts)` encodes directly to PNG.
- **Non-blocking cancellable rendering**: `doc.RenderPageRgbaAsync(ctx, page, opts)` and `doc.RenderPagePngAsync(ctx, page, opts)` offload rasterization to a worker thread and honor `context.Context` cancellation/deadlines.

### License

[MIT](LICENSE). Made by [Ray](https://github.com/so1ve) & [Ekesti Labs](https://github.com/ekesti) with ♥️
