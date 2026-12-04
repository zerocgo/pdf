package pdf

import (
	stdimage "image"
	"io"
)

// DefaultRenderOptions returns options rendering a page at 1x scale (72 DPI)
// with a transparent background.
func DefaultRenderOptions() RenderOptions {
	return RenderOptions{
		ScaleX: 1,
		ScaleY: 1,
	}
}

// DocumentOpenReader reads all bytes from r and opens a PDF document.
func DocumentOpenReader(r io.Reader) (*Document, error) {
	data, err := io.ReadAll(r)
	if err != nil {
		return nil, err
	}
	return DocumentOpen(data)
}

// DocumentOpenReaderWithPassword reads all bytes from r and opens a
// password-protected PDF document.
func DocumentOpenReaderWithPassword(r io.Reader, password string) (*Document, error) {
	data, err := io.ReadAll(r)
	if err != nil {
		return nil, err
	}
	return DocumentOpenWithPassword(data, password)
}

// RenderPageImage renders the given zero-based page into a standard premultiplied *image.RGBA.
func (o *Document) RenderPageImage(pageIndex uint, opts RenderOptions) (*stdimage.RGBA, error) {
	info, err := o.MeasurePage(pageIndex, opts)
	if err != nil {
		return nil, err
	}
	img := stdimage.NewRGBA(stdimage.Rect(0, 0, int(info.Width), int(info.Height)))
	if _, err := o.RenderPageRgbaInto(pageIndex, opts, img.Pix); err != nil {
		return nil, err
	}
	return img, nil
}
