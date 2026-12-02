#!/usr/bin/env bash
set -euo pipefail
dir=${1:-daemon/src}
[ -d "$dir" ] || { echo "no dir: $dir" >&2; exit 1; }
row() { printf "%-34s %5d  %s\n" "$1" "$(grep -rE --include='*.zig' -- "$2" "$dir" | wc -l)" "$3"; }
row 'async_limit = .nothing'      'async_limit = \.nothing'          'io.async runs inline'
row 'concurrent_limit = .nothing' 'concurrent_limit = \.nothing'     'io.concurrent fails'
row 'std.Thread.spawn'            'std\.Thread\.spawn'               'prefer Io.Group/async'
row 'mem.eql dispatch chains'     'if \(std\.mem\.eql\(u8, [a-z_]+, "' 'stringToEnum + switch'
row 'allocPrint'                  'allocPrint'                       'print into writer/bufPrint'
row 'catch {}'                    'catch \{\}'                       'ok only in defer'
row 'catch unreachable'           'catch unreachable'                'never on I/O or alloc'
row 'deprecated indexOf*'         'mem\.(lastI|i)ndexOf'             'use mem.find*'
row 'deprecated copyForwards/Backwards' 'mem\.copy(Forwards|Backwards)' 'use @memmove'
row 'std.builtin'                 'std\.builtin\b'                   'use std.lang'
row '@cImport'                    '@cImport'                         'deprecated'
row 'std.c.getenv'                'std\.c\.getenv'                   'use environ_map'
row 'anyerror'                    'anyerror'                         'narrow error sets'
row 'usingnamespace'              'usingnamespace'                   'removed'
echo '--- good signs'
row 'comptime'                    'comptime'                         ''
row 'StaticStringMap/stringToEnum' 'StaticStringMap|stringToEnum'    ''
row '@Vector'                     '@Vector'                          ''
row 'MultiArrayList'              'MultiArrayList'                   ''
row 'errdefer'                    'errdefer'                         ''
row 'test blocks'                 '^test '                           ''
