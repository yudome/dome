#include <fontconfig/fontconfig.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int dome_fc_match(const char *family, char *out, size_t len) {
	if (!out || len == 0) return -1;
	out[0] = '\0';
	if (!FcInit()) return -1;
	FcPattern *pat = FcNameParse((const FcChar8 *)(family && *family ? family : "sans"));
	if (!pat) return -1;
	FcConfigSubstitute(NULL, pat, FcMatchPattern);
	FcDefaultSubstitute(pat);
	FcResult result;
	FcPattern *match = FcFontMatch(NULL, pat, &result);
	FcPatternDestroy(pat);
	if (!match) return -1;
	FcChar8 *file = NULL;
	int ok = FcPatternGetString(match, FC_FILE, 0, &file) == FcResultMatch && file != NULL;
	int written = ok ? snprintf(out, len, "%s", (const char *)file) : -1;
	FcPatternDestroy(match);
	if (written < 0 || (size_t)written >= len) return -1;
	return written;
}

int dome_fc_families(unsigned char **out, size_t *len) {
	if (!out || !len) return -1;
	*out = NULL;
	*len = 0;
	if (!FcInit()) return -1;
	FcPattern *pat = FcNameParse((const FcChar8 *)":lang=en");
	if (!pat) return -1;
	FcObjectSet *os = FcObjectSetBuild(FC_FAMILY, NULL);
	if (!os) {
		FcPatternDestroy(pat);
		return -1;
	}
	FcFontSet *fs = FcFontList(NULL, pat, os);
	FcObjectSetDestroy(os);
	FcPatternDestroy(pat);
	if (!fs) return -1;
	size_t cap = 256, used = 0;
	unsigned char *buf = malloc(cap);
	if (!buf) {
		FcFontSetDestroy(fs);
		return -1;
	}
	for (int i = 0; i < fs->nfont; i++) {
		FcChar8 *family = NULL;
		if (FcPatternGetString(fs->fonts[i], FC_FAMILY, 0, &family) != FcResultMatch || !family) continue;
		size_t n = strlen((const char *)family);
		if (used + n + 1 > cap) {
			size_t next = cap;
			while (used + n + 1 > next) next *= 2;
			unsigned char *grown = realloc(buf, next);
			if (!grown) {
				free(buf);
				FcFontSetDestroy(fs);
				return -1;
			}
			buf = grown;
			cap = next;
		}
		memcpy(buf + used, family, n);
		used += n;
		buf[used++] = '\n';
	}
	FcFontSetDestroy(fs);
	if (used == 0) {
		free(buf);
		return 0;
	}
	*out = buf;
	*len = used;
	return 0;
}

void dome_fc_free(void *p) {
	free(p);
}
