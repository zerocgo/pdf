package pdf

import (
	"fmt"
	"strings"
	"testing"
)

func buildBenchPDF() []byte {
	var stream strings.Builder
	stream.WriteString("0.96 0.97 0.99 rg 0 0 256 256 re f\n")
	for i := range 36 {
		x := (i%6)*40 + 10
		y := (i/6)*40 + 10
		r := float64((i*37)%255) / 255.0
		g := float64((i*73)%255) / 255.0
		bl := float64((i*113)%255) / 255.0
		fmt.Fprintf(&stream, "%.2f %.2f %.2f rg %d %d 30 30 re f\n", r, g, bl, x, y)
	}
	stream.WriteString("0 0 0 rg BT /F1 12 Tf 12 232 Td (ZeroCGO PDF Benchmark Page) Tj 0 -18 Td (Pure Rust hayro rendering without cgo) Tj ET\n")
	content := stream.String()

	objects := []string{
		"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
		"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
		"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 256 256] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>\nendobj\n",
		fmt.Sprintf("4 0 obj\n<< /Length %d >>\nstream\n%sendstream\nendobj\n", len(content), content),
		"5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
	}
	return assembleTestPDF(objects, 0)
}

func BenchmarkDocumentOpen(b *testing.B) {
	initTestLib(b)
	data := buildBenchPDF()
	b.ResetTimer()
	for b.Loop() {
		doc, err := DocumentOpen(data)
		if err != nil {
			b.Fatalf("DocumentOpen: %v", err)
		}
		_ = doc.PageCount()
		doc.Close()
	}
}

func BenchmarkRenderPage256Into(b *testing.B) {
	initTestLib(b)
	doc, err := DocumentOpen(buildBenchPDF())
	if err != nil {
		b.Fatalf("DocumentOpen: %v", err)
	}
	defer doc.Close()

	opts := DefaultRenderOptions()
	dst := make([]byte, 256*256*4)
	b.ResetTimer()
	for b.Loop() {
		if _, err := doc.RenderPageRgbaInto(0, opts, dst); err != nil {
			b.Fatalf("RenderPageRgbaInto: %v", err)
		}
	}
}

func BenchmarkRenderPage512Into(b *testing.B) {
	initTestLib(b)
	doc, err := DocumentOpen(buildBenchPDF())
	if err != nil {
		b.Fatalf("DocumentOpen: %v", err)
	}
	defer doc.Close()

	opts := DefaultRenderOptions()
	opts.ScaleX = 2.0
	opts.ScaleY = 2.0
	dst := make([]byte, 512*512*4)
	b.ResetTimer()
	for b.Loop() {
		if _, err := doc.RenderPageRgbaInto(0, opts, dst); err != nil {
			b.Fatalf("RenderPageRgbaInto: %v", err)
		}
	}
}

func BenchmarkExtractPageText(b *testing.B) {
	initTestLib(b)
	doc, err := DocumentOpen(buildBenchPDF())
	if err != nil {
		b.Fatalf("DocumentOpen: %v", err)
	}
	defer doc.Close()

	b.ResetTimer()
	for b.Loop() {
		if _, err := doc.ExtractPageText(0); err != nil {
			b.Fatalf("ExtractPageText: %v", err)
		}
	}
}
