using System.Text.Json;

namespace Echoplex.Services;

/// <summary>
/// Lectura de los datos del usuario sin confundir «no se pudo leer» con «no hay nada»: antes, un antivirus o una copia de
/// seguridad con el archivo cogido un instante, o un archivo a medias tras un apagón, dejaban todo vacío, y el siguiente
/// guardado escribía ese vacío encima.
/// </summary>
internal static class JsonStore
{
    public enum Result { Ok, Missing, Damaged, Locked }

    public static Result Read<T>(string path, out T? value) where T : class
    {
        value = null;
        for (int attempt = 0; ; attempt++)
        {
            try
            {
                if (!File.Exists(path)) return Result.Missing;
                value = JsonSerializer.Deserialize<T>(File.ReadAllText(path));
                return value == null ? Result.Damaged : Result.Ok;
            }
            catch (JsonException)
            {
                return Result.Damaged;
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                if (attempt >= 30) return Result.Locked;
                Thread.Sleep(100);
            }
        }
    }

    /// <summary>Aparta un archivo dañado (al lado, con «.danado») para que el siguiente guardado no lo borre.</summary>
    public static void SetAside(string path)
    {
        try
        {
            File.Copy(path, path + ".danado", overwrite: true);
        }
        catch
        {
            // sin copia
        }
    }

    /// <summary>A un temporal, hasta el disco, y luego a su sitio: ni un cierre a medias ni un apagón dejan el archivo roto.</summary>
    public static void WriteDurable(string path, byte[] bytes)
    {
        var tmp = path + ".tmp";
        using (var fs = File.Create(tmp))
        {
            fs.Write(bytes);
            fs.Flush(flushToDisk: true);
        }
        File.Move(tmp, path, true);
    }
}
