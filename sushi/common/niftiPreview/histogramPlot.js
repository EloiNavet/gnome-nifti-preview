// SPDX-License-Identifier: GPL-2.0-or-later
// nifti-preview: the histogram of an image's values with the window shown as
// a band, drawn with Cairo. Toolkit independent, like timecoursePlot.js: the
// viewers give it a Cairo context and a function that makes Pango layouts.
//
// The histogram is the backend's (`stats.histogram`: 64 classes between the
// smallest and the largest value of the sample its statistics are made of).
// The heights are on a logarithmic scale: the background of an image would
// otherwise flatten everything else.

const PangoCairo = imports.gi.PangoCairo;
const Spectrum = imports.niftiPreview.spectrumPlot;

const MARGIN = {left: 12, right: 12, top: 6, bottom: 18};

/**
 * Heights (0 to 1, logarithmic) of `counts` gathered into `columns` columns
 * (each the sum of the classes it covers); 0 for an empty column only.
 */
function histogramBars(counts, columns) {
    const n = counts.length;
    const w = Math.max(1, Math.min(columns, n));
    const sums = [];
    for (let c = 0; c < w; c++) {
        let s = 0;
        for (let k = Math.floor(c * n / w); k < Math.floor((c + 1) * n / w); k++)
            s += counts[k];
        sums.push(s);
    }
    const top = Math.log1p(Math.max(0, ...sums));
    return sums.map(s => (top > 0 ? Math.log1p(s) / top : 0));
}

/**
 * Where the window [low, high] is across a histogram (0 to 1 from its
 * smallest to its largest value), cut to it; null when it misses it.
 */
function windowSpan(histogram, window) {
    const {low, high} = histogram;
    if (!window || !(high > low) || !Number.isFinite(window.low) || !Number.isFinite(window.high))
        return null;
    const at = x => (x - low) / (high - low);
    const a = Math.max(0, at(window.low)), b = Math.min(1, at(window.high));
    return b >= a && b >= 0 && a <= 1 ? [a, b] : null;
}

var HistogramPlot = class HistogramPlot {
    /** `histogram`: {low, high, counts}; `window`: {low, high} of the grey levels shown. */
    constructor(histogram, window) {
        this.histogram = histogram;
        this.window = window;
    }

    _text(cr, makeLayout, text, x, y, alpha, anchor = 'left') {
        const layout = makeLayout(text);
        const [, logical] = layout.get_pixel_extents();
        const dx = anchor === 'right' ? -logical.width : 0;
        cr.setSourceRGBA(1, 1, 1, alpha);
        cr.moveTo(Math.round(x + dx), Math.round(y));
        PangoCairo.show_layout(cr, layout);
    }

    draw(cr, w, h, makeLayout) {
        cr.setSourceRGB(0, 0, 0);
        cr.paint();
        const hist = this.histogram;
        const plotW = w - MARGIN.left - MARGIN.right;
        const plotH = h - MARGIN.top - MARGIN.bottom;
        if (!hist?.counts?.length || plotW < 16 || plotH < 8)
            return;
        // The window, as a band behind the bars.
        const span = windowSpan(hist, this.window);
        if (span) {
            cr.setSourceRGBA(0.38, 0.68, 1.0, 0.25);
            cr.rectangle(MARGIN.left + span[0] * plotW, MARGIN.top, Math.max(1, (span[1] - span[0]) * plotW), plotH);
            cr.fill();
        }
        // One bar a pixel at most.
        const bars = histogramBars(hist.counts, Math.floor(plotW));
        const bw = plotW / bars.length;
        cr.setSourceRGBA(0.85, 0.85, 0.85, 0.9);
        bars.forEach((b, i) => {
            if (b > 0) {
                const bh = Math.max(1, b * plotH);
                cr.rectangle(MARGIN.left + i * bw, MARGIN.top + plotH - bh, Math.max(1, bw - (bw > 3 ? 1 : 0)), bh);
            }
        });
        cr.fill();
        this._text(cr, makeLayout, Spectrum.formatValue(hist.low), MARGIN.left, MARGIN.top + plotH + 2, 0.6);
        this._text(cr, makeLayout, Spectrum.formatValue(hist.high), w - MARGIN.right, MARGIN.top + plotH + 2, 0.6, 'right');
    }
};
