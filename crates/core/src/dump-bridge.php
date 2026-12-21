<?php
// Written by Liberty while Dumps is on. It records dump() and dd() calls and changes nothing else.
// Laravel and Symfony only define these two when nothing else has, so these come first.

if (!function_exists('liberty_dump_record')) {
    function liberty_dump_record($kind, array $vars)
    {
        $log = '__LOG__';
        $at = debug_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS, 2)[1];
        $text = [];
        foreach ($vars as $key => $value) {
            $text[] = (is_int($key) ? '' : $key.': ').liberty_dump_text($value);
        }
        $web = isset($_SERVER['REQUEST_METHOD']);
        $line = json_encode([
            'at' => microtime(true),
            'kind' => $kind,
            'file' => isset($at['file']) ? $at['file'] : '',
            'line' => isset($at['line']) ? $at['line'] : 0,
            // Without the query string: it can carry tokens.
            'source' => $web
                ? $_SERVER['REQUEST_METHOD'].' '.strtok($_SERVER['REQUEST_URI'], '?')
                : implode(' ', array_map('basename', array_slice(isset($_SERVER['argv']) ? $_SERVER['argv'] : [], 0, 2))),
            'text' => substr(implode("\n", $text), 0, 65536),
        ], JSON_INVALID_UTF8_SUBSTITUTE | JSON_PARTIAL_OUTPUT_ON_ERROR);
        clearstatcache(true, $log);
        // Start again rather than grow for ever.
        $flags = @filesize($log) > 4194304 ? LOCK_EX : FILE_APPEND | LOCK_EX;
        @file_put_contents($log, $line."\n", $flags);
    }

    function liberty_dump_text($value)
    {
        // The application's own dumper, once Composer has loaded it, lays objects out best.
        if (class_exists('Symfony\Component\VarDumper\Cloner\VarCloner')) {
            $cloner = new Symfony\Component\VarDumper\Cloner\VarCloner();
            $dumper = new Symfony\Component\VarDumper\Dumper\CliDumper();
            $dumper->setColors(false);
            return rtrim($dumper->dump($cloner->cloneVar($value), true));
        }
        return rtrim(print_r($value, true));
    }

}

if (!function_exists('dump')) {
    function dump(...$vars)
    {
        liberty_dump_record('dump', $vars);
        // Shown as before, and called from here directly: the dumpers count frames to find your line.
        foreach ($vars as $key => $value) {
            class_exists('Symfony\Component\VarDumper\VarDumper') ? Symfony\Component\VarDumper\VarDumper::dump($value, is_int($key) ? null : $key) : var_dump($value);
        }
        return count($vars) > 1 ? $vars : ($vars ? reset($vars) : null);
    }
}

if (!function_exists('dd')) {
    function dd(...$vars)
    {
        liberty_dump_record('dd', $vars);
        if (PHP_SAPI !== 'cli' && !headers_sent()) {
            header('HTTP/1.1 500 Internal Server Error');
        }
        // Shown as before, and called from here directly: the dumpers count frames to find your line.
        foreach ($vars as $key => $value) {
            class_exists('Symfony\Component\VarDumper\VarDumper') ? Symfony\Component\VarDumper\VarDumper::dump($value, is_int($key) ? null : $key) : var_dump($value);
        }
        exit(1);
    }
}
