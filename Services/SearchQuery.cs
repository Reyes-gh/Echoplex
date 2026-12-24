using System.Globalization;
using System.Text;

namespace Echoplex.Services;

/// <summary>
/// Búsqueda que perdona: sin acentos ni mayúsculas («beyonce» encuentra «Beyoncé»), sin signos («acdc» encuentra
/// «AC/DC») y con alguna errata («beatels» encuentra «The Beatles», «metalica» encuentra «Metallica»). Cada palabra
/// buscada tiene que aparecer en algún campo, y los resultados se ordenan por lo bien que encajan: primero lo que es
/// exactamente eso, luego lo que empieza así, lo que lo contiene y, al final, lo que se parece.
/// </summary>
public sealed class SearchQuery
{
    private readonly string[] _terms;
    private readonly string _whole;

    public SearchQuery(string query)
    {
        _terms = Fold(query).Split(' ', StringSplitOptions.RemoveEmptyEntries);
        _whole = string.Join(' ', _terms);
    }

    public bool IsEmpty => _terms.Length == 0;

    /// <summary>
    /// Cuánto encaja (0 = no encaja). <paramref name="fields"/>: los textos con su peso (el título pesa más que la ruta).
    /// </summary>
    public double Score(params (string text, double weight)[] fields) =>
        ScoreFolded(fields.Select(f => (Fold(f.text), f.weight)).ToArray());

    /// <summary>Como <see cref="Score"/>, con los textos ya pasados por <see cref="Fold"/> (para no repetirlo en cada tecla).</summary>
    public double ScoreFolded(params (string words, double weight)[] folded) => ScoreFolded(folded.AsSpan());

    public double ScoreFolded(ReadOnlySpan<(string words, double weight)> folded)
    {
        if (_terms.Length == 0) return 0;
        double total = 0;
        foreach (var term in _terms)
        {
            double best = 0;
            foreach (var (words, weight) in folded)
            {
                double q = Quality(term, words);
                if (q * weight > best) best = q * weight;
            }
            if (best == 0) return 0; // cada palabra tiene que estar en algún sitio
            total += best;
        }
        // un campo que es exactamente lo buscado (el título entero, el artista entero) va primero
        foreach (var (words, weight) in folded)
            if (words == _whole) total += 50 * weight;
        return total;
    }

    /// <summary>Lo bien que está una palabra en un texto: palabra exacta, principio de palabra, dentro, o parecida.</summary>
    private static double Quality(string term, string text)
    {
        if (text.Length == 0) return 0;
        // la mejor de todas las veces que sale: «one» en «someone one» es la palabra entera, no el final de otra
        double found = 0;
        for (int at = text.IndexOf(term, StringComparison.Ordinal); at >= 0; at = text.IndexOf(term, at + 1, StringComparison.Ordinal))
        {
            bool start = at == 0 || text[at - 1] == ' ';
            bool end = at + term.Length == text.Length || text[at + term.Length] == ' ';
            if (start && end) return 10;
            found = Math.Max(found, start ? 7 : 4);
        }
        if (found > 0) return found;
        // sin espacios ni signos: «acdc» en «ac dc», «ledzeppelin» en «led zeppelin»
        if (term.Length >= 3 && ContainsJoined(text, term)) return 3;
        // erratas: una letra de más, de menos, cambiada o dos cambiadas de sitio (dos en palabras largas)
        if (term.Length < 4) return 0;
        int allowed = term.Length >= 8 ? 2 : 1;
        var rest = text.AsSpan();
        while (rest.Length > 0)
        {
            int space = rest.IndexOf(' ');
            var word = space < 0 ? rest : rest[..space];
            rest = space < 0 ? default : rest[(space + 1)..];
            if (word.Length < 3) continue;
            if (Distance(term, word, allowed) <= allowed) return 2;
            // también al principio de una palabra más larga («metal» → «metallica»)
            if (word.Length > term.Length && Distance(term, word[..term.Length], allowed) <= allowed) return 1.5;
        }
        return 0;
    }

    /// <summary>¿Está <paramref name="term"/> en <paramref name="text"/> saltándose los espacios del texto?</summary>
    private static bool ContainsJoined(string text, string term)
    {
        for (int i = 0; i < text.Length; i++)
        {
            if (text[i] != term[0]) continue;
            int t = 1;
            for (int j = i + 1; t < term.Length && j < text.Length; j++)
            {
                if (text[j] == ' ') continue;
                if (text[j] != term[t]) break;
                t++;
            }
            if (t == term.Length) return true;
        }
        return false;
    }

    /// <summary>Distancia de Damerau-Levenshtein (con trasposiciones), cortando en cuanto pasa de <paramref name="max"/>.</summary>
    private static int Distance(ReadOnlySpan<char> a, ReadOnlySpan<char> b, int max)
    {
        if (Math.Abs(a.Length - b.Length) > max) return max + 1;
        // solo hacen falta tres filas de la tabla: la de ahora y las dos de antes (la de más atrás, para las trasposiciones)
        int width = b.Length + 1;
        Span<int> rows = width * 3 <= 384 ? stackalloc int[width * 3] : new int[width * 3];
        Span<int> before = rows[..width], last = rows.Slice(width, width), now = rows.Slice(width * 2, width);
        for (int j = 0; j < width; j++) last[j] = j;
        for (int i = 1; i <= a.Length; i++)
        {
            now[0] = i;
            int rowMin = int.MaxValue;
            for (int j = 1; j <= b.Length; j++)
            {
                int cost = a[i - 1] == b[j - 1] ? 0 : 1;
                int v = Math.Min(Math.Min(last[j] + 1, now[j - 1] + 1), last[j - 1] + cost);
                if (i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1]) v = Math.Min(v, before[j - 2] + 1);
                now[j] = v;
                rowMin = Math.Min(rowMin, v);
            }
            if (rowMin > max) return max + 1;
            var oldest = before;
            before = last;
            last = now;
            now = oldest;
        }
        return last[b.Length];
    }

    /// <summary>Minúsculas, sin acentos y con los signos convertidos en espacios (uno solo entre palabras).</summary>
    public static string Fold(string s)
    {
        var sb = new StringBuilder(s.Length);
        bool space = true;
        foreach (var c in Decompose(s))
        {
            var cat = CharUnicodeInfo.GetUnicodeCategory(c);
            if (cat == UnicodeCategory.NonSpacingMark) continue;
            if (char.IsLetterOrDigit(c))
            {
                sb.Append(char.ToLowerInvariant(c));
                space = false;
            }
            else if (!space)
            {
                sb.Append(' ');
                space = true;
            }
        }
        return sb.ToString().TrimEnd();
    }

    /// <summary>
    /// Las letras separadas de sus acentos. Un nombre con Unicode inválido (medio emoji, que Windows admite en un archivo)
    /// se limpia antes: Normalize lanza con él, y uno solo dejaba sin resultados toda la búsqueda.
    /// </summary>
    internal static string Decompose(string s)
    {
        if (Ascii.IsValid(s)) return s;
        try
        {
            return s.Normalize(NormalizationForm.FormD);
        }
        catch (ArgumentException)
        {
            return Encoding.UTF8.GetString(Encoding.UTF8.GetBytes(s)).Normalize(NormalizationForm.FormD);
        }
    }
}
