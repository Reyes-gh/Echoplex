using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Echoplex;

/// <summary>
/// Filas de alto fijo, una debajo de otra, dentro de una página que se desplaza entera. Se ve igual que un StackPanel, pero
/// al cambiar el ancho solo recalcula las filas que están a la vista (y alguna más); las otras, cuando se llega a ellas.
/// </summary>
public sealed class RowsPanel : Panel
{
    public double RowHeight { get; set; }

    /// <summary>Lo que se prepara por encima y por debajo de lo que se ve.</summary>
    private const double Ahead = 60;

    private ScrollViewer? _scroll;
    private (int First, int Last) _shown;

    public RowsPanel()
    {
        Loaded += (s, e) =>
        {
            DependencyObject? up = this;
            while (up != null && up is not ScrollViewer) up = VisualTreeHelper.GetParent(up);
            _scroll = up as ScrollViewer;
            if (_scroll != null) _scroll.ScrollChanged += OnScroll;
            InvalidateMeasure();
        };
        Unloaded += (s, e) =>
        {
            if (_scroll != null) _scroll.ScrollChanged -= OnScroll;
            _scroll = null;
        };
    }

    private void OnScroll(object sender, ScrollChangedEventArgs e)
    {
        var (first, last) = InView();
        if (first < _shown.First || last > _shown.Last) InvalidateMeasure();
    }

    /// <summary>Las filas a la vista; todas, si no se sabe.</summary>
    private (int, int) InView(double ahead = 0)
    {
        int count = InternalChildren.Count;
        if (_scroll == null || !IsArrangeValid && ActualHeight == 0 || !_scroll.IsAncestorOf(this)) return (0, count - 1);
        double top = TransformToAncestor(_scroll).Transform(default).Y;
        int first = (int)Math.Floor((-top - ahead) / RowHeight);
        int last = (int)Math.Floor((_scroll.ActualHeight - top + ahead) / RowHeight);
        return (Math.Max(0, first), Math.Min(count - 1, last));
    }

    protected override Size MeasureOverride(Size available)
    {
        _shown = InView(Ahead);
        double width = 0;
        for (int i = 0; i < InternalChildren.Count; i++)
        {
            var row = InternalChildren[i];
            // las nuevas, siempre: hay que saber su tamaño al menos una vez
            if (i >= _shown.First && i <= _shown.Last || row.DesiredSize.Height == 0) row.Measure(new Size(available.Width, RowHeight));
            width = Math.Max(width, row.DesiredSize.Width);
        }
        return new Size(double.IsInfinity(available.Width) ? width : Math.Min(width, available.Width), RowHeight * InternalChildren.Count);
    }

    protected override Size ArrangeOverride(Size final)
    {
        for (int i = 0; i < InternalChildren.Count; i++)
        {
            var row = InternalChildren[i];
            bool placed = row.RenderSize.Height > 0 && VisualTreeHelper.GetOffset(row).Y == i * RowHeight;
            if (i >= _shown.First && i <= _shown.Last || !placed) row.Arrange(new Rect(0, i * RowHeight, final.Width, RowHeight));
        }
        return final;
    }
}
