/* The reference XML reader for paranoid-xml's conformance tests: expat, with namespaces, on documents
 * the tests make. Standard input: documents, each a 4-byte little-endian length and its bytes.
 * Standard output, the same way: the events of each as text, every field ended by U+0002 and every
 * event by U+0001 (neither can stand in an XML document), and last "ok" or "error N". */
#include <expat.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static char *out;
static size_t len, room;
static int in_text;

static void put(const char *s, size_t n) {
  if (len + n > room) {
    room = (len + n) * 2 + 4096;
    out = realloc(out, room);
    if (!out) exit(3);
  }
  memcpy(out + len, s, n);
  len += n;
}
static void field(const char *s) {
  put(s, strlen(s));
  put("\2", 1);
}
static void finish(void) { put("\1", 1); }
static void event(const char *kind) {
  if (in_text) finish();
  in_text = 0;
  field(kind);
}
/* expat's triplet, URI|local|prefix, or URI|local, or local: as prefix, local, URI. */
static void name(const char *s) {
  char copy[65536];
  if (strlen(s) >= sizeof copy) exit(4);
  strcpy(copy, s);
  char *local = strchr(copy, '\3'), *prefix = NULL;
  if (local) {
    *local++ = 0;
    prefix = strchr(local, '\3');
    if (prefix) *prefix++ = 0;
  }
  field(prefix ? prefix : "");
  field(local ? local : copy);
  field(local ? copy : "");
}
static void start(void *u, const char *n, const char **a) {
  (void)u;
  event("start");
  name(n);
  for (; *a; a += 2) {
    name(a[0]);
    field(a[1]);
  }
  finish();
}
static void end(void *u, const char *n) {
  (void)u;
  event("end");
  name(n);
  finish();
}
static void text(void *u, const char *s, int n) {
  (void)u;
  if (!in_text) event("text");
  in_text = 1;
  put(s, (size_t)n);
}
static void comment(void *u, const char *s) {
  (void)u;
  event("comment");
  field(s);
  finish();
}
static void instruction(void *u, const char *t, const char *d) {
  (void)u;
  event("instruction");
  field(t);
  field(d);
  finish();
}
static int in_doctype;
static void doctype(void *u, const char *n, const char *sys, const char *pub, int subset) {
  (void)u;
  (void)subset;
  event("doctype");
  field(n);
  field(pub ? pub : "-");
  field(sys ? sys : "-");
  finish();
}
/* Comments and instructions within a document type are not the reader's to give. */
static void doctype_start(void *u, const char *n, const char *sys, const char *pub, int subset) {
  doctype(u, n, sys, pub, subset);
  in_doctype = 1;
}
static void doctype_end(void *u) {
  (void)u;
  in_doctype = 0;
}
static void outer_comment(void *u, const char *s) {
  if (!in_doctype) comment(u, s);
}
static void outer_instruction(void *u, const char *t, const char *d) {
  if (!in_doctype) instruction(u, t, d);
}

int main(void) {
  unsigned char head[4];
  while (fread(head, 1, 4, stdin) == 4) {
    uint32_t n = head[0] | head[1] << 8 | head[2] << 16 | (uint32_t)head[3] << 24;
    char *doc = malloc(n + 1);
    if (!doc || fread(doc, 1, n, stdin) != n) return 2;
    len = 0;
    in_text = in_doctype = 0;
    XML_Parser p = XML_ParserCreateNS(NULL, '\3');
    XML_SetReturnNSTriplet(p, 1);
    XML_SetElementHandler(p, start, end);
    XML_SetCharacterDataHandler(p, text);
    XML_SetCommentHandler(p, outer_comment);
    XML_SetProcessingInstructionHandler(p, outer_instruction);
    XML_SetDoctypeDeclHandler(p, doctype_start, doctype_end);
    int ok = XML_Parse(p, doc, (int)n, 1) == XML_STATUS_OK;
    if (in_text) finish();
    char last[32];
    if (ok) strcpy(last, "ok");
    else snprintf(last, sizeof last, "error %d", (int)XML_GetErrorCode(p));
    put(last, strlen(last));
    unsigned char size[4] = {len & 255, len >> 8 & 255, len >> 16 & 255, len >> 24 & 255};
    fwrite(size, 1, 4, stdout);
    fwrite(out, 1, len, stdout);
    XML_ParserFree(p);
    free(doc);
  }
  return 0;
}
