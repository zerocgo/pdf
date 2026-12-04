package pdf

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"image/png"
	"os"
	"strings"
	"testing"

	scarf "github.com/ekesti/scarf/runtime"
)

func assembleTestPDF(objects []string, infoRef int) []byte {
	var b strings.Builder
	b.WriteString("%PDF-1.4\n")
	offsets := make([]int, len(objects))
	for i, obj := range objects {
		offsets[i] = b.Len()
		b.WriteString(obj)
	}

	xrefOffset := b.Len()
	fmt.Fprintf(&b, "xref\n0 %d\n", len(objects)+1)
	b.WriteString("0000000000 65535 f \n")
	for _, off := range offsets {
		fmt.Fprintf(&b, "%010d 00000 n \n", off)
	}
	infoEntry := ""
	if infoRef > 0 {
		infoEntry = fmt.Sprintf(" /Info %d 0 R", infoRef)
	}
	fmt.Fprintf(&b, "trailer\n<< /Size %d /Root 1 0 R%s >>\nstartxref\n%d\n%%%%EOF\n", len(objects)+1, infoEntry, xrefOffset)
	return []byte(b.String())
}

func buildTestPDF() []byte {
	page0Stream := "1 0 0 rg 0 0 16 16 re f 0 1 0 rg 16 0 16 16 re f\n"
	page1Stream := "0 0 1 rg 0 0 10 10 re f\n"

	objects := []string{
		"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
		"2 0 obj\n<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>\nendobj\n",
		"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 32 16] /Contents 4 0 R >>\nendobj\n",
		fmt.Sprintf("4 0 obj\n<< /Length %d >>\nstream\n%sendstream\nendobj\n", len(page0Stream), page0Stream),
		"5 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 20 10] /Contents 6 0 R >>\nendobj\n",
		fmt.Sprintf("6 0 obj\n<< /Length %d >>\nstream\n%sendstream\nendobj\n", len(page1Stream), page1Stream),
	}
	return assembleTestPDF(objects, 0)
}

func buildRichTestPDF() []byte {
	textStream := "BT /F1 12 Tf 10 60 Td (Hello ZeroCGO) Tj 0 -18 Td [(Line) -250 (Two)] TJ ET\n"

	objects := []string{
		"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
		"2 0 obj\n<< /Type /Pages /Kids [3 0 R 6 0 R 7 0 R 8 0 R] /Count 4 >>\nendobj\n",
		"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>\nendobj\n",
		fmt.Sprintf("4 0 obj\n<< /Length %d >>\nstream\n%sendstream\nendobj\n", len(textStream), textStream),
		"5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
		"6 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /Rotate 90 >>\nendobj\n",
		"7 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /Rotate 180 >>\nendobj\n",
		"8 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 50] /Rotate 270 >>\nendobj\n",
		// /Title uses UTF-16BE BOM ("ZeroCGO Café"), /Author uses PDFDocEncoding.
		"9 0 obj\n<< /Title <FEFF005A00650072006F00430047004F002000430061006600E9> /Author (Ray & Ekesti) /Subject (PDF Bindings) /Creator (zerocgo-pdf) /Producer (hayro) >>\nendobj\n",
	}
	return assembleTestPDF(objects, 9)
}

func initTestLib(t testing.TB) {
	t.Helper()
	if p := os.Getenv("SCARF_TEST_LIB"); p != "" {
		SetDefaultOptions(scarf.WithPath(p))
		if err := Init(); err != nil {
			t.Fatalf("Init(%q): %v", p, err)
		}
		return
	}
	if err := Init(); err != nil {
		if os.Getenv("SCARF_REQUIRE_EMBEDDED") != "" {
			t.Fatalf("Init (embedded required): %v", err)
		}
		t.Skipf("native library not available (set SCARF_TEST_LIB or build with embedded libs): %v", err)
	}
}

type failingReader struct {
	err error
}

func (f failingReader) Read([]byte) (int, error) {
	return 0, f.err
}

func TestDocumentInspectAndRenderImage(t *testing.T) {
	initTestLib(t)

	doc, err := DocumentOpen(buildTestPDF())
	if err != nil {
		t.Fatalf("DocumentOpen: %v", err)
	}
	defer doc.Close()

	if got := doc.PageCount(); got != 2 {
		t.Fatalf("PageCount = %d, want 2", got)
	}

	sz0, err := doc.PageSize(0)
	if err != nil {
		t.Fatalf("PageSize(0): %v", err)
	}
	if sz0.Width != 32 || sz0.Height != 16 {
		t.Fatalf("PageSize(0) = %+v, want {32 16}", sz0)
	}

	sz1, err := doc.PageSize(1)
	if err != nil {
		t.Fatalf("PageSize(1): %v", err)
	}
	if sz1.Width != 20 || sz1.Height != 10 {
		t.Fatalf("PageSize(1) = %+v, want {20 10}", sz1)
	}

	img0, err := doc.RenderPageImage(0, DefaultRenderOptions())
	if err != nil {
		t.Fatalf("RenderPageImage(0): %v", err)
	}
	if img0.Bounds().Dx() != 32 || img0.Bounds().Dy() != 16 {
		t.Fatalf("bounds = %v, want 32x16", img0.Bounds())
	}
	left := img0.RGBAAt(4, 8)
	right := img0.RGBAAt(24, 8)
	if left.R != 255 || left.G != 0 || left.B != 0 || left.A != 255 {
		t.Fatalf("left pixel = %+v, want red", left)
	}
	if right.R != 0 || right.G != 255 || right.B != 0 || right.A != 255 {
		t.Fatalf("right pixel = %+v, want green", right)
	}

	// Page 1 has a blue left half and unpainted right half.
	img1Transparent, err := doc.RenderPageImage(1, DefaultRenderOptions())
	if err != nil {
		t.Fatalf("RenderPageImage(1) transparent: %v", err)
	}
	bluePx := img1Transparent.RGBAAt(4, 5)
	emptyPx := img1Transparent.RGBAAt(15, 5)
	if bluePx.R != 0 || bluePx.G != 0 || bluePx.B != 255 || bluePx.A != 255 {
		t.Fatalf("blue pixel = %+v, want blue", bluePx)
	}
	if emptyPx.R != 0 || emptyPx.G != 0 || emptyPx.B != 0 || emptyPx.A != 0 {
		t.Fatalf("unpainted pixel = %+v, want transparent", emptyPx)
	}

	// Custom background color fills unpainted area.
	bg := uint32(0x112233ff)
	img1Bg, err := doc.RenderPageImage(1, RenderOptions{
		ScaleX:         1,
		ScaleY:         1,
		BackgroundRgba: &bg,
	})
	if err != nil {
		t.Fatalf("RenderPageImage(1) background: %v", err)
	}
	bgPx := img1Bg.RGBAAt(15, 5)
	if bgPx.R != 0x11 || bgPx.G != 0x22 || bgPx.B != 0x33 || bgPx.A != 0xff {
		t.Fatalf("background pixel = %+v, want #112233ff", bgPx)
	}

	// 2x scaling produces 64x32.
	scaled, err := doc.RenderPageImage(0, RenderOptions{
		ScaleX: 2,
		ScaleY: 2,
	})
	if err != nil {
		t.Fatalf("RenderPageImage scaled: %v", err)
	}
	if scaled.Bounds().Dx() != 64 || scaled.Bounds().Dy() != 32 {
		t.Fatalf("scaled bounds = %v, want 64x32", scaled.Bounds())
	}

	// Explicit width preserves aspect ratio when height is 0.
	infoFitW, err := doc.MeasurePage(0, RenderOptions{Width: 64})
	if err != nil {
		t.Fatalf("MeasurePage fit width: %v", err)
	}
	if infoFitW.Width != 64 || infoFitW.Height != 32 || infoFitW.ByteLen != 64*32*4 {
		t.Fatalf("fit width info = %+v, want 64x32", infoFitW)
	}
}

func TestMetadataRotationAndTextExtraction(t *testing.T) {
	initTestLib(t)

	doc, err := DocumentOpen(buildRichTestPDF())
	if err != nil {
		t.Fatalf("DocumentOpen(rich): %v", err)
	}
	defer doc.Close()

	info := doc.Info()
	if info.PageCount != 4 {
		t.Fatalf("Info.PageCount = %d, want 4", info.PageCount)
	}
	if info.Title == nil || *info.Title != "ZeroCGO Café" {
		t.Fatalf("Info.Title = %v, want ZeroCGO Café", info.Title)
	}
	if info.Author == nil || *info.Author != "Ray & Ekesti" {
		t.Fatalf("Info.Author = %v, want Ray & Ekesti", info.Author)
	}
	if info.Subject == nil || *info.Subject != "PDF Bindings" {
		t.Fatalf("Info.Subject = %v, want PDF Bindings", info.Subject)
	}
	if info.Creator == nil || *info.Creator != "zerocgo-pdf" {
		t.Fatalf("Info.Creator = %v, want zerocgo-pdf", info.Creator)
	}
	if info.Producer == nil || *info.Producer != "hayro" {
		t.Fatalf("Info.Producer = %v, want hayro", info.Producer)
	}

	wantRotations := []uint16{0, 90, 180, 270}
	for i, want := range wantRotations {
		got, err := doc.PageRotation(uint(i))
		if err != nil {
			t.Fatalf("PageRotation(%d): %v", i, err)
		}
		if got != want {
			t.Fatalf("PageRotation(%d) = %d, want %d", i, got, want)
		}
	}
	_, err = doc.PageRotation(4)
	var outOfRange PdfErrorPageOutOfRange
	if !errors.As(err, &outOfRange) || outOfRange.Page != 4 || outOfRange.Count != 4 {
		t.Fatalf("PageRotation(4) err = %T (%v), want PdfErrorPageOutOfRange{4, 4}", err, err)
	}

	text, err := doc.ExtractPageText(0)
	if err != nil {
		t.Fatalf("ExtractPageText(0): %v", err)
	}
	if text != "Hello ZeroCGO\nLine Two" {
		t.Fatalf("ExtractPageText(0) = %q, want %q", text, "Hello ZeroCGO\nLine Two")
	}

	emptyText, err := doc.ExtractPageText(1)
	if err != nil {
		t.Fatalf("ExtractPageText(1): %v", err)
	}
	if emptyText != "" {
		t.Fatalf("ExtractPageText(1) = %q, want empty", emptyText)
	}

	_, err = doc.ExtractPageText(4)
	if !errors.As(err, &outOfRange) {
		t.Fatalf("ExtractPageText(4) err = %T (%v), want PdfErrorPageOutOfRange", err, err)
	}
}

func TestAsyncRenderingAndReaderHelpers(t *testing.T) {
	initTestLib(t)

	doc, err := DocumentOpenReader(bytes.NewReader(buildTestPDF()))
	if err != nil {
		t.Fatalf("DocumentOpenReader: %v", err)
	}
	defer doc.Close()

	docPw, err := DocumentOpenReaderWithPassword(bytes.NewReader(buildTestPDF()), "")
	if err != nil {
		t.Fatalf("DocumentOpenReaderWithPassword: %v", err)
	}
	defer docPw.Close()

	readErr := errors.New("boom reader")
	if _, err := DocumentOpenReader(failingReader{err: readErr}); !errors.Is(err, readErr) {
		t.Fatalf("DocumentOpenReader(failing) = %v, want %v", err, readErr)
	}
	if _, err := DocumentOpenReaderWithPassword(failingReader{err: readErr}, ""); !errors.Is(err, readErr) {
		t.Fatalf("DocumentOpenReaderWithPassword(failing) = %v, want %v", err, readErr)
	}

	syncRGBA, err := doc.RenderPageRgba(0, DefaultRenderOptions())
	if err != nil {
		t.Fatalf("RenderPageRgba: %v", err)
	}
	defer syncRGBA.Close()

	asyncRGBA, err := doc.RenderPageRgbaAsync(context.Background(), 0, DefaultRenderOptions())
	if err != nil {
		t.Fatalf("RenderPageRgbaAsync: %v", err)
	}
	defer asyncRGBA.Close()
	if !bytes.Equal(asyncRGBA.Bytes(), syncRGBA.Bytes()) {
		t.Fatalf("RenderPageRgbaAsync output differed from synchronous render")
	}

	asyncPNG, err := doc.RenderPagePngAsync(context.Background(), 0, DefaultRenderOptions())
	if err != nil {
		t.Fatalf("RenderPagePngAsync: %v", err)
	}
	defer asyncPNG.Close()
	decoded, err := png.Decode(bytes.NewReader(asyncPNG.Bytes()))
	if err != nil {
		t.Fatalf("png.Decode(asyncPNG): %v", err)
	}
	if decoded.Bounds().Dx() != 32 || decoded.Bounds().Dy() != 16 {
		t.Fatalf("async png bounds = %v, want 32x16", decoded.Bounds())
	}

	// Pre-canceled context returns context.Canceled immediately.
	canceledCtx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := doc.RenderPageRgbaAsync(canceledCtx, 0, DefaultRenderOptions()); !errors.Is(err, context.Canceled) {
		t.Fatalf("RenderPageRgbaAsync(canceled) = %v, want context.Canceled", err)
	}
	if _, err := doc.RenderPagePngAsync(canceledCtx, 0, DefaultRenderOptions()); !errors.Is(err, context.Canceled) {
		t.Fatalf("RenderPagePngAsync(canceled) = %v, want context.Canceled", err)
	}
}

func TestOwnedBytesIntoPNGAndErrors(t *testing.T) {
	initTestLib(t)

	doc, err := DocumentOpenWithPassword(buildTestPDF(), "")
	if err != nil {
		t.Fatalf("DocumentOpenWithPassword: %v", err)
	}
	defer doc.Close()

	ob, err := doc.RenderPageRgba(0, DefaultRenderOptions())
	if err != nil {
		t.Fatalf("RenderPageRgba: %v", err)
	}
	defer ob.Close()
	if ob.Len() != 32*16*4 {
		t.Fatalf("OwnedBytes len = %d, want %d", ob.Len(), 32*16*4)
	}
	raw := ob.Bytes()
	leftOff := (8*32 + 4) * 4
	if raw[leftOff] != 255 || raw[leftOff+1] != 0 || raw[leftOff+2] != 0 || raw[leftOff+3] != 255 {
		t.Fatalf("RenderPageRgba left pixel = %v, want red", raw[leftOff:leftOff+4])
	}

	// RenderPageRgbaInto directly into Go buffer.
	dst := make([]byte, 32*16*4)
	info, err := doc.RenderPageRgbaInto(0, DefaultRenderOptions(), dst)
	if err != nil {
		t.Fatalf("RenderPageRgbaInto: %v", err)
	}
	if info.Width != 32 || info.Height != 16 || info.ByteLen != uint(len(dst)) {
		t.Fatalf("RenderPageRgbaInto info = %+v, want 32x16", info)
	}
	rightOff := (8*32 + 24) * 4
	if dst[rightOff] != 0 || dst[rightOff+1] != 255 || dst[rightOff+2] != 0 || dst[rightOff+3] != 255 {
		t.Fatalf("RenderPageRgbaInto right pixel = %v, want green", dst[rightOff:rightOff+4])
	}

	// RenderPagePng decodes cleanly with standard image/png.
	pngBytes, err := doc.RenderPagePng(0, DefaultRenderOptions())
	if err != nil {
		t.Fatalf("RenderPagePng: %v", err)
	}
	defer pngBytes.Close()
	decoded, err := png.Decode(bytes.NewReader(pngBytes.Bytes()))
	if err != nil {
		t.Fatalf("png.Decode: %v", err)
	}
	if decoded.Bounds().Dx() != 32 || decoded.Bounds().Dy() != 16 {
		t.Fatalf("decoded png bounds = %v, want 32x16", decoded.Bounds())
	}

	// Out-of-range page index returns PdfErrorPageOutOfRange.
	_, err = doc.PageSize(2)
	var outOfRange PdfErrorPageOutOfRange
	if !errors.As(err, &outOfRange) || outOfRange.Page != 2 || outOfRange.Count != 2 {
		t.Fatalf("expected PdfErrorPageOutOfRange{2, 2}, got %T (%v)", err, err)
	}

	// Buffer too small returns PdfErrorBufferTooSmall.
	_, err = doc.RenderPageRgbaInto(0, DefaultRenderOptions(), make([]byte, 8))
	var tooSmall PdfErrorBufferTooSmall
	if !errors.As(err, &tooSmall) || tooSmall.Need != 32*16*4 || tooSmall.Got != 8 {
		t.Fatalf("expected PdfErrorBufferTooSmall, got %T (%v)", err, err)
	}

	// Oversized target width returns PdfErrorInvalidDimensions.
	_, err = doc.MeasurePage(0, RenderOptions{Width: 70000})
	var invalidDims PdfErrorInvalidDimensions
	if !errors.As(err, &invalidDims) {
		t.Fatalf("expected PdfErrorInvalidDimensions, got %T (%v)", err, err)
	}

	// Invalid bytes return PdfErrorParse.
	_, err = DocumentOpen([]byte("not a valid pdf"))
	var parseErr PdfErrorParse
	if !errors.As(err, &parseErr) {
		t.Fatalf("expected PdfErrorParse, got %T (%v)", err, err)
	}
}
