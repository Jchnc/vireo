#include "tree_sitter/parser.h"

#include <stdlib.h>

#ifdef _MSC_VER
#pragma warning(disable : 4100)
#elif defined(__GNUC__) || defined(__clang__)
#pragma GCC diagnostic ignored "-Wunused-parameter"
#endif

enum TokenType { FAKE_EOL };

// Whether the end of the file has already produced its FAKE_EOL. It lives in
// the payload of each scanner: the upstream scanner kept it in one static
// shared by every parser, so parsers on several threads overwrote each
// other's state and could emit FAKE_EOL at the end of the file forever.
typedef struct {
  bool reached_eof;
} Scanner;

bool tree_sitter_properties_external_scanner_scan(void *payload, TSLexer *lexer, const bool *valid_symbols) {
  Scanner *scanner = (Scanner *)payload;
  lexer->result_symbol = FAKE_EOL;
  return scanner->reached_eof = !scanner->reached_eof && valid_symbols[FAKE_EOL] && lexer->eof(lexer);
}

unsigned tree_sitter_properties_external_scanner_serialize(void *payload, char *buffer) {
  Scanner *scanner = (Scanner *)payload;
  buffer[0] = (char)scanner->reached_eof;
  return 1;
}

void tree_sitter_properties_external_scanner_deserialize(void *payload, const char *buffer, unsigned length) {
  Scanner *scanner = (Scanner *)payload;
  scanner->reached_eof = length > 0 && buffer[0] != 0;
}

void *tree_sitter_properties_external_scanner_create() { return calloc(1, sizeof(Scanner)); }

void tree_sitter_properties_external_scanner_destroy(void *payload) { free(payload); }
