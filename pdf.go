package pdf

import stdimage "image"

// DefaultRenderOptions returns options rendering a page at 1x scale (72 DPI)
// with a transparent background.
func DefaultRenderOptions() RenderOptions {
	return RenderOptions{
		ScaleX: 1,
		ScaleY: 1,
	}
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
