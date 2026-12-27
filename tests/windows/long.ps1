# Long documents, to see how long they take. For Windows PowerShell 5.
#   long.ps1 make <folder>           writes photos.pdf and text.pdf there
#   long.ps1 print <printer> <kind>  prints the like from an ordinary program
param($do, $where, $kind)
$ErrorActionPreference = 'Stop'
Add-Type -ReferencedAssemblies System.Drawing @'
using System; using System.Collections.Generic; using System.Drawing; using System.Drawing.Imaging; using System.Drawing.Printing; using System.IO; using System.Runtime.InteropServices; using System.Text;
public static class LongDocument {
    // As large as the picture of a phone, with the noise that real ones have.
    public static byte[] Photo(int seed) {
        var r = new Random(seed); int w = 2400, h = 3200;
        using (var b = new Bitmap(w, h, PixelFormat.Format24bppRgb)) {
            var d = b.LockBits(new Rectangle(0, 0, w, h), ImageLockMode.WriteOnly, b.PixelFormat);
            var row = new byte[d.Stride];
            for (int y = 0; y < h; y++) {
                for (int x = 0; x < w; x++) for (int c = 0; c < 3; c++)
                    row[x * 3 + c] = (byte)(120 + 90 * Math.Sin((x + seed * 99) / (190.0 + 60 * c)) * Math.Cos(y / 310.0) + r.Next(24));
                Marshal.Copy(row, 0, d.Scan0 + y * d.Stride, row.Length);
            }
            b.UnlockBits(d);
            var m = new MemoryStream(); b.Save(m, ImageFormat.Jpeg); return m.ToArray();
        }
    }
    static string Line(Random r) {
        var words = "laporan jualan bulan ini pelanggan alamat jumlah harga kuantiti invois resit tarikh nombor projek mesyuarat keputusan".Split(' ');
        var s = new StringBuilder(); while (s.Length < 80) s.Append(words[r.Next(words.Length)]).Append(' '); return s.ToString();
    }
    public static void Pdf(string path, int pages, bool photos) {
        var r = new Random(1); var at = new List<long>();
        using (var f = File.Create(path)) {
            Action<string> put = s => { var b = Encoding.ASCII.GetBytes(s); f.Write(b, 0, b.Length); };
            Action<string, byte[]> obj = (head, body) => {
                at.Add(f.Position); put(at.Count + " 0 obj\n" + head + "\n");
                if (body != null) { put("stream\n"); f.Write(body, 0, body.Length); put("\nendstream\n"); }
                put("endobj\n");
            };
            put("%PDF-1.4\n");
            obj("<< /Type /Catalog /Pages 2 0 R >>", null);
            var kids = new StringBuilder(); for (int i = 0; i < pages; i++) kids.Append(4 + i * 3).Append(" 0 R ");
            obj("<< /Type /Pages /Count " + pages + " /Kids [" + kids + "] >>", null);
            obj("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>", null);
            for (int i = 0; i < pages; i++) {
                int n = 4 + i * 3;
                obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents " + (n + 1) + " 0 R /Resources << /Font << /F 3 0 R >> /XObject << /P " + (n + 2) + " 0 R >> >> >>", null);
                var c = new StringBuilder();
                if (photos) c.Append("595 0 0 842 0 0 cm /P Do");
                else for (int l = 0; l < 55; l++) c.Append("BT /F 11 Tf 50 " + (790 - l * 13) + " Td (" + Line(r) + ") Tj ET\n");
                var b = Encoding.ASCII.GetBytes(c.ToString()); obj("<< /Length " + b.Length + " >>", b);
                var p = photos ? Photo(i) : new byte[0];
                obj("<< /Type /XObject /Subtype /Image /Width 2400 /Height 3200 /BitsPerComponent 8 /ColorSpace /DeviceRGB /Filter /DCTDecode /Length " + p.Length + " >>", p);
            }
            long x = f.Position; put("xref\n0 " + (at.Count + 1) + "\n0000000000 65535 f \n");
            foreach (var a in at) put(a.ToString("D10") + " 00000 n \n");
            put("trailer << /Size " + (at.Count + 1) + " /Root 1 0 R >>\nstartxref\n" + x + "\n%%EOF\n");
        }
    }
    public static void Print(string printer, string name, int pages, bool photos) {
        var d = new PrintDocument(); d.PrinterSettings.PrinterName = printer; d.DocumentName = name; d.PrintController = new StandardPrintController();
        int n = 0; var r = new Random(1); var font = new Font("Arial", 11);
        d.PrintPage += (o, e) => {
            if (photos) using (var i = Image.FromStream(new MemoryStream(Photo(n)))) e.Graphics.DrawImage(i, e.PageBounds);
            else for (int l = 0; l < 50; l++) e.Graphics.DrawString(Line(r), font, Brushes.Black, 50, 50 + l * 19);
            e.HasMorePages = ++n < pages;
        };
        d.Print();
    }
}
'@
$pages = @{ photos = 10; text = 60 }
if ($do -eq 'make') { foreach ($k in $pages.Keys) { [LongDocument]::Pdf("$where\$k.pdf", $pages[$k], $k -eq 'photos') } }
else { [LongDocument]::Print($where, "long $kind", $pages[$kind], $kind -eq 'photos') }
