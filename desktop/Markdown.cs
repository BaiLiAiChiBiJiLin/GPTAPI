using System;
using System.Linq;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;
using System.Windows.Media;

namespace GptApi {
partial class Shell : Window {
    static readonly Regex MdInline = new Regex(@"\x60[^\x60]+\x60|\*\*[^*]+\*\*|__[^_]+__");
    static readonly Regex MdHeading = new Regex(@"\A(#{1,6})[ \t]+");
    static readonly Regex MdList = new Regex(@"\A( {0,12})([-+*]|[0-9]{1,6}[.)])[ \t]+");
    static readonly Regex MdSeparator = new Regex(@"\A:?-{3,}:?\z");
    static readonly FontFamily MdMono = new FontFamily("Consolas, Microsoft YaHei UI");

    // No markup loaders, embedded objects from the message, URL resolution or commands.
    // Keep the original selectable text when a message exceeds the layout budget.
    FrameworkElement RenderAnswer(string text) {
        text = text ?? "";
        if (text.Length <= 65536) {
            string[] lines = text.Replace("\r\n","\n").Replace('\r','\n').Split('\n');
            if (lines.Length <= 480 && lines.All(s => s.Length <= 8192)) {
                var doc = MdDocument(lines);
                if (doc != null) {
                    var view = new RichTextBox(doc) {
                        IsReadOnly = true, IsDocumentEnabled = true, IsUndoEnabled = false, AllowDrop = false,
                        Foreground = ink, Background = Brushes.Transparent, CaretBrush = ink,
                        FontSize = 15, BorderThickness = new Thickness(0), Padding = new Thickness(0),
                        HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
                        VerticalScrollBarVisibility = ScrollBarVisibility.Disabled
                    };
                    DataObject.AddCopyingHandler(view, (s,e) => { if (e.IsDragDrop) e.CancelCommand(); });
                    return view;
                }
            }
        }
        var plain = Box(text);
        plain.IsReadOnly = true;
        plain.IsUndoEnabled = false;
        plain.AllowDrop = false;
        plain.TextWrapping = TextWrapping.Wrap;
        plain.Background = Brushes.Transparent;
        plain.BorderThickness = new Thickness(0);
        plain.FontSize = 15;
        plain.Padding = new Thickness(3);
        DataObject.AddCopyingHandler(plain, (s,e) => { if (e.IsDragDrop) e.CancelCommand(); });
        return plain;
    }

    Paragraph MdParagraph(string text, ref int budget) {
        var p = new Paragraph { Margin = new Thickness(0,2,0,4), LineHeight = 24 };
        int start = 0;
        foreach (Match m in MdInline.Matches(text)) {
            if (--budget < 0) return p;
            if (m.Index > start) p.Inlines.Add(new Run(text.Substring(start,m.Index-start)));
            bool code = m.Value[0] == '\x60';
            int trim = code ? 1 : 2;
            var span = new Run(m.Value.Substring(trim,m.Length - trim * 2));
            if (code) {
                span.FontFamily = MdMono;
                span.Background = soft;
                span.FontSize = 14;
            } else span.FontWeight = FontWeights.Bold;
            p.Inlines.Add(span);
            start = m.Index + m.Length;
        }
        if (start < text.Length) p.Inlines.Add(new Run(text.Substring(start)));
        return p;
    }

    Section MdCode(string language, string code) {
        var box = new Section {
            BorderBrush = edge, BorderThickness = new Thickness(1), Background = rail,
            Padding = new Thickness(11,5,11,10), Margin = new Thickness(0,7,0,9)
        };
        var header = new DockPanel();
        var copy = Btn("复制代码", delegate {
            try { Clipboard.SetText(code, TextDataFormat.UnicodeText); }
            catch { Warn("剪贴板暂时不可用，请选中代码后重试。"); }
        });
        copy.IsEnabled = code.Length != 0;
        copy.Padding = new Thickness(8,3,8,3);
        DockPanel.SetDock(copy,Dock.Right);
        header.Children.Add(copy);
        header.Children.Add(Note(language.Length > 0 ? language : "代码"));
        box.Blocks.Add(new BlockUIContainer(header) { Margin = new Thickness(0,0,0,4) });
        box.Blocks.Add(new Paragraph(new Run(code)) {
            Margin = new Thickness(0), FontFamily = MdMono, FontSize = 14, LineHeight = 21
        });
        return box;
    }

    static string[] MdCells(string line) {
        if (!line.Contains("|") || line.Contains("\\|")) return null;
        string row = line.Trim();
        if (row.StartsWith("|",StringComparison.Ordinal)) row = row.Substring(1);
        if (row.EndsWith("|",StringComparison.Ordinal)) row = row.Substring(0,row.Length-1);
        var cells = row.Split(new[]{'|'},11);
        if (cells.Length < 2 || cells.Length > 10) return null;
        return cells.Select(c => c.Trim()).ToArray();
    }

    Table MdTable(string[] lines, ref int index, ref int budget, ref int cellsLeft) {
        if (index + 1 >= lines.Length) return null;
        string[] values = MdCells(lines[index]);
        if (values == null) return null;
        string[] markers = MdCells(lines[index+1]);
        if (markers == null || values.Length != markers.Length || !markers.All(m => MdSeparator.IsMatch(m))) return null;
        var table = new Table { CellSpacing = 0, Margin = new Thickness(0,6,0,10),
            BorderBrush = edge, BorderThickness = new Thickness(1,1,0,0) };
        var group = new TableRowGroup();
        table.RowGroups.Add(group);
        for (int i=0; i<markers.Length; ++i) table.Columns.Add(new TableColumn());
        bool first = true;
        while (values != null && values.Length == markers.Length) {
            cellsLeft -= values.Length;
            if (cellsLeft < 0) return null;
            var row = new TableRow { Background = first ? soft : paper };
            for (int col=0; col<values.Length; ++col) {
                var body = MdParagraph(values[col],ref budget);
                if (budget < 0) return null;
                body.Margin = new Thickness(0);
                body.FontSize = 14;
                if (first) body.FontWeight = FontWeights.SemiBold;
                if (markers[col].EndsWith(":",StringComparison.Ordinal))
                    body.TextAlignment = markers[col].StartsWith(":",StringComparison.Ordinal) ?
                        TextAlignment.Center : TextAlignment.Right;
                row.Cells.Add(new TableCell(body) { BorderBrush = edge, BorderThickness = new Thickness(0,0,1,1),
                    Padding = new Thickness(7,4,7,4) });
            }
            group.Rows.Add(row);
            ++index; // skip the separator after the header, then each additional row
            first = false;
            values = index+1 < lines.Length ? MdCells(lines[index+1]) : null;
        }
        return table;
    }

    FlowDocument MdDocument(string[] lines) {
        var doc = new FlowDocument {
            FontFamily = FontFamily, FontSize = 15, Foreground = ink, PagePadding = new Thickness(3),
            TextAlignment = TextAlignment.Left, IsHyphenationEnabled = false
        };
        int budget = 900, cellsLeft = 240, codeLeft = 20;
        bool gap = false;
        for (int i=0; i<lines.Length; ++i) {
            string line = lines[i], trimmed = line.TrimStart();
            if (trimmed.Length == 0) { gap = true; continue; }
            if (trimmed.StartsWith("\x60\x60\x60",StringComparison.Ordinal) ||
                trimmed.StartsWith("~~~",StringComparison.Ordinal)) {
                if (--codeLeft < 0) return null;
                int n = 3;
                while (n < trimmed.Length && trimmed[n] == trimmed[0]) n++;
                string language = trimmed.Substring(n).Trim();
                int start = ++i;
                while (i < lines.Length) {
                    string fence = lines[i].Trim();
                    if (fence.Length >= n && fence.All(c => c == trimmed[0])) break;
                    ++i;
                }
                doc.Blocks.Add(MdCode(language, String.Join("\n",lines,start,i-start)));
                gap = false;
                continue;
            }
            var table = MdTable(lines,ref i,ref budget,ref cellsLeft);
            if (budget < 0 || cellsLeft < 0) return null;
            if (table != null) { doc.Blocks.Add(table); gap = false; continue; }
            var heading = MdHeading.Match(trimmed);
            var list = MdList.Match(line);
            if (heading.Success) line = trimmed.Substring(heading.Length);
            else if (list.Success) {
                string mark = list.Groups[2].Value;
                line = (mark.Length == 1 ? "•" : mark) + "  " + line.Substring(list.Length);
            }
            var p = MdParagraph(line,ref budget);
            if (budget < 0) return null;
            if (heading.Success) {
                p.FontSize = Math.Max(16,25 - 2 * heading.Groups[1].Length);
                p.FontWeight = FontWeights.Bold;
                p.LineHeight = p.FontSize + 10;
                p.Margin = new Thickness(0,doc.Blocks.Count == 0 ? 0 : 10,0,6);
            } else if (list.Success) {
                p.TextIndent = -21;
                p.Margin = new Thickness(27 + list.Groups[1].Length * 7,gap ? 8 : 1,0,2);
            } else if (gap) p.Margin = new Thickness(0,8,0,4);
            doc.Blocks.Add(p);
            gap = false;
        }
        return doc.Blocks.Count > 0 ? doc : null;
    }
}
}
