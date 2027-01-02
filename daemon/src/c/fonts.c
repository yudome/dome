#define _GNU_SOURCE
#include <fontconfig/fontconfig.h>
#include <stdio.h>
#include <stdlib.h>

int dome_fc_match(const char *family, char *out, size_t len) {
	if (!out || !len || !FcInit()) return -1;
	FcPattern *pat = FcNameParse((const FcChar8 *)(family && *family ? family : "sans"));
	if (!pat) return -1;
	FcConfigSubstitute(NULL, pat, FcMatchPattern);
	FcDefaultSubstitute(pat);
	FcResult result;
	FcPattern *match = FcFontMatch(NULL, pat, &result);
	FcPatternDestroy(pat);
	if (!match) return -1;
	FcChar8 *file = NULL;
	int n = FcPatternGetString(match, FC_FILE, 0, &file) == FcResultMatch && file ? snprintf(out, len, "%s", (const char *)file) : -1;
	FcPatternDestroy(match);
	return n < 0 || (size_t)n >= len ? -1 : n;
}

int dome_fc_families(unsigned char **out, size_t *len) {
	if (!out || !len || !FcInit()) return -1;
	*out = NULL;
	*len = 0;
	FcPattern *pat = FcNameParse((const FcChar8 *)":lang=en");
	FcObjectSet *os = FcObjectSetBuild(FC_FAMILY, NULL);
	if (!pat || !os) {
		FcPatternDestroy(pat);
		FcObjectSetDestroy(os);
		return -1;
	}
	FcFontSet *fs = FcFontList(NULL, pat, os);
	FcObjectSetDestroy(os);
	FcPatternDestroy(pat);
	if (!fs) return -1;
	FILE *f = open_memstream((char **)out, len);
	if (!f) {
		FcFontSetDestroy(fs);
		return -1;
	}
	for (int i = 0; i < fs->nfont; i++) {
		FcChar8 *family = NULL;
		if (FcPatternGetString(fs->fonts[i], FC_FAMILY, 0, &family) == FcResultMatch && family) fprintf(f, "%s\n", (const char *)family);
	}
	FcFontSetDestroy(fs);
	if (fclose(f) != 0) {
		free(*out);
		*out = NULL;
		*len = 0;
		return -1;
	}
	if (*len == 0) {
		free(*out);
		*out = NULL;
	}
	return 0;
}

void dome_fc_free(void *p) {
	free(p);
}
