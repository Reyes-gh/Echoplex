using System.Globalization;
using System.Text;

namespace Echoplex.Services;

/// <summary>
/// El filtro de las páginas: cada palabra escrita tiene que estar en alguno de los textos, sin mirar mayúsculas ni
/// acentos. Con los textos ya preparados (<see cref="Plain"/>) basta una búsqueda directa; los que tienen letras que no
/// son un signo encima de una latina («ß», cirílico, japonés…) se comparan con las reglas completas de Unicode.
/// </summary>
public sealed class TextFilter
{
    private const CompareOptions Options = CompareOptions.IgnoreCase | CompareOptions.IgnoreNonSpace;
    private static readonly CompareInfo Compare = CultureInfo.InvariantCulture.CompareInfo;
    private readonly (string Text, string Plain, bool Ascii)[] _terms;

    public TextFilter(string filter) =>
        _terms = filter.Split(' ', StringSplitOptions.RemoveEmptyEntries).Select(t => (t, Plain(t), Ascii.IsValid(Plain(t)))).ToArray();

    public bool IsEmpty => _terms.Length == 0;

    public bool Matches(string text1, string plain1, string text2, string plain2, string text3 = "", string plain3 = "")
    {
        foreach (var (text, plain, ascii) in _terms)
            if (!Has(text1, plain1, text, plain, ascii) && !Has(text2, plain2, text, plain, ascii) && !Has(text3, plain3, text, plain, ascii))
                return false;
        return true;
    }

    private static bool Has(string source, string sourcePlain, string term, string termPlain, bool termAscii) =>
        sourcePlain.Length > 0 && (termAscii && Ascii.IsValid(sourcePlain)
            ? sourcePlain.Contains(termPlain, StringComparison.Ordinal)
            : Compare.IndexOf(source, term, Options) >= 0);

    /// <summary>En minúsculas y sin acentos, con sus signos.</summary>
    public static string Plain(string s)
    {
        if (Ascii.IsValid(s)) return s.ToLowerInvariant();
        var sb = new StringBuilder(s.Length);
        foreach (var c in SearchQuery.Decompose(s))
            if (CharUnicodeInfo.GetUnicodeCategory(c) != UnicodeCategory.NonSpacingMark) sb.Append(char.ToLowerInvariant(c));
        return sb.ToString();
    }
}
