/**
 * @file LESS grammar for tree-sitter
 * @author jimliang <769925821@qq.com>
 * @license MIT
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const CSS = require('tree-sitter-css/grammar');

module.exports = grammar(CSS, {
  name: 'less',

  externals: ($, original) => original.concat([
    $._concat,
  ]),

  conflicts: $ => [
    [$.id_selector, $._mixin_name]
  ],

  rules: {
    _top_level_item: ($, original) => choice(
      original,
      $.plugin_statement,
      $.mixin_statement,
      $.mixin_definition,
      $.each_statement,
      $.detached_ruleset,
      $.detached_call,
    ),

    _block_item: ($, original) => choice(
      original,
      $.plugin_statement,
      $.mixin_statement,
      $.mixin_definition,
      $.extend_statement,
      $.each_statement,
      $.detached_ruleset,
      $.detached_call,
    ),

    // `@frame();`: the call of a detached ruleset.
    detached_call: $ => seq(
      alias(choice($.variable, $.at_keyword), $.function_name),
      '(',
      ')',
      ';',
    ),

    // `@frame: { color: red };`: rules kept in a variable, to be called as `@frame();`.
    detached_ruleset: $ => seq(
      alias(choice($.variable, $.at_keyword), $.property_name),
      ':',
      $.block,
      optional(';'),
    ),

    // Selectors

    _selector: ($, original) => choice(
      original,
      alias($._concatenated_identifier, $.tag_name),
    ),

    class_selector: $ => prec(1, seq(
      optional($._selector),
      choice('.', $.nesting_selector),
      alias(
        choice($.identifier, $._concatenated_identifier, $._hyphen_concatenated_identifier),
        $.class_name,
      ),
    )),

    id_selector: $ => seq(
      optional($._selector),
      '#',
      alias(choice($.identifier, $._concatenated_identifier), $.id_name),
    ),

    attribute_selector: $ => seq(
      optional($._selector),
      '[',
      alias(
        choice($.identifier, $._concatenated_identifier, $.namespace_selector),
        $.attribute_name,
      ),
      optional(seq(
        choice('=', '~=', '^=', '|=', '*=', '$='),
        $._value,
      )),
      ']',
    ),

    pseudo_class_selector: $ => seq(
      optional($._selector),
      alias($._pseudo_class_selector_colon, ':'),
      alias(choice($.identifier, $._concatenated_identifier), $.class_name),
      optional(alias($.pseudo_class_arguments, $.arguments)),
    ),

    // Declarations

    declaration: $ => prec(1, seq(
      alias(
        choice($.identifier, $.variable, $._concatenated_identifier, $.at_keyword),
        $.property_name,
      ),
      optional($.merge_identifier),
      ':',
      $._value,
      repeat(seq(optional(','), $._value)),
      optional($.important),
      ';',
    )),

    // The declaration that ends a block needs no `;`, and is named like the others.
    last_declaration: $ => prec(1, seq(
      alias(
        choice($.identifier, $.variable, $._concatenated_identifier, $.at_keyword),
        $.property_name,
      ),
      optional($.merge_identifier),
      ':',
      $._value,
      repeat(seq(optional(','), $._value)),
      optional($.important),
    )),

    mixin_definition: $ => seq(
      $._mixin_name,
      $.parameters,
      optional($.when_condition),
      $.block,
    ),

    // Media queries

    _query: ($, original) => choice(
      original,
      prec(-1, $.interpolation),
    ),

    media_statement: $ => seq(
      '@media',
      sep1(',', choice($._query, $.variable)),
      $.block,
    ),

    // Property Values

    _value: ($, original) => choice(
      original,
      $.value_value,
      $.property_value,
      prec(-1, choice(
        $.nesting_selector,
        $._concatenated_identifier,
        $.list_value,
      )),
      $.variable,
      $.escaped_string,
      alias($.negated_variable, $.variable),
      $.negated_value,
    ),

    // `-(@gap / 2)`: a group with its sign, which a difference could not tell from.
    negated_value: $ => seq('-', $.parenthesized_value),

    // A string may hold `@{variables}`, which Less replaces by their values.
    string_value: $ => choice(
      seq("'", repeat(choice($.interpolation, $._single_quoted_text, $._lone_at)), "'"),
      seq('"', repeat(choice($.interpolation, $._double_quoted_text, $._lone_at)), '"'),
    ),

    // An `@` that opens no interpolation, because no `{` follows it.
    _lone_at: _ => token.immediate('@'),

    _single_quoted_text: _ => token.immediate(prec(1, /([^'\n@\\]|\\(.|\n)|@[^{'\n\\])+/)),
    _double_quoted_text: _ => token.immediate(prec(1, /([^"\n@\\]|\\(.|\n)|@[^{"\n\\])+/)),

    // `-@gap`: a variable with its sign, which a sum could not tell from a difference.
    negated_variable: _ => token(seq('-', /@[a-zA-Z_-][a-zA-Z0-9_-]*/)),

    // `~"calc(100% - @{gap})"`: text that Less passes on as it is.
    escaped_string: $ => seq('~', $.string_value),

    parameters: $ => seq('(', sep(choice(',', ';'), choice($.parameter, $.rest_parameter)), ')'),

    parameter: $ => seq(
      repeat1($._value),
      optional(seq(
        ':',
        field('default', repeat1($._value)),
      )),
    ),

    rest_parameter: $ => seq(optional($.variable), '...'),

    each_statement: $ => seq(
      'each',
      '(',
      $._value,
      ',',
      $.block,
      ')',
      ';'
    ),

    // mixnin
    // A call and a definition start alike, so their parentheses are one rule.
    mixin_statement: $ => seq(
      alias($._mixin_name, $.function_name),
      optional($.parameters),
      optional($.important),
      ';',
    ),

    extend_statement: $ => seq(
      $._selector,
      ':extend',
      alias(
        $._extend_arguments,
        $.arguments,
      ),
      ';'
    ),

    plugin_statement: $ => seq('@plugin', $._value, ';'),

    import_statement: $ => seq(
      '@import',
      optional($._value),
      $._value,
      sep(',', $._query),
      ';',
    ),

    // `%("%d/%d", @a, @b)` formats a string, and is the one function that has no name to read.
    call_expression: $ => seq(
      alias(choice($.identifier, $.plain_value, token(prec(-1, '%'))), $.function_name),
      $.arguments,
    ),

    // Where a sign could end the sum or begin the value that follows, it is the sum's: `0 -(@a)`.
    binary_expression: $ => prec.left(1, seq(
      $._value,
      choice('+', '-', '*', '/', '=', '==', '<', '>', '!=', '<=', '>=', '=<'),
      $._value,
    )),

    // A guard: `when (@a > 0) and (default())`. Several conditions are joined by `and` or `,`.
    when_condition: $ => seq(
      'when',
      sep1(choice('and', ','), seq(optional('not'), '(', $._value, ')')),
    ),

    // A rule whose selectors are guarded as well.
    rule_set: $ => seq(
      $.selectors,
      optional($.when_condition),
      $.block,
    ),

    list_value: $ => seq(
      '(',
      sep2(',', $._value),
      ')',
    ),

    interpolation: $ => seq('@{', $._value, '}'),

    _concatenated_identifier: $ => choice(
      seq(
        $.identifier,
        repeat1(seq(
          $._concat,
          choice($.interpolation, $.identifier, alias(token.immediate('-'), $.identifier)),
        )),
      ),
      seq(
        $.interpolation,
        repeat(seq(
          $._concat,
          choice($.interpolation, $.identifier, alias(token.immediate('-'), $.identifier)),
        )),
      ),
    ),

    // `&-@{state}`: a suffix that starts with the hyphen, which only a class can be given.
    _hyphen_concatenated_identifier: $ => seq(
      alias(token.immediate('-'), $.identifier),
      $._concat,
      $.interpolation,
      repeat(seq(
        $._concat,
        choice($.interpolation, $.identifier, alias(token.immediate('-'), $.identifier)),
      )),
    ),

    _extend_arguments: $ =>
      seq('(',
        $._selector,
        ')'
      ),

    _mixin_name: $ => seq(
      // namespace
      optional(
        seq('#', alias($.identifier, $.id_name)
        ),
      ),
      optional('>'),
      '.',
      alias($.identifier, $.class_name),
    ),

    property_value: $ => choice(
      seq('$', alias($.identifier, $.property_name)),
      seq('${', alias($.identifier, $.property_name), '}'),
    ),

    value_value: $ => seq('@@', alias($.identifier, $.property_name)),

    variable: _ => /([a-zA-Z_]+\.)?@[a-zA-Z-_][a-zA-Z0-9-_]*/,

    merge_identifier: _ => choice('+', '+_'),
  },
});

/**
 * Creates a rule to optionally match one or more of the rules separated by `separator`
 *
 * @param {RuleOrLiteral} separator
 *
 * @param {RuleOrLiteral} rule
 *
 * @return {ChoiceRule}
 *
 */
function sep(separator, rule) {
  return optional(sep1(separator, rule));
}
/**
 * Creates a rule to match one or more of the rules separated by `separator`
 *
 * @param {RuleOrLiteral} separator
 *
 * @param {RuleOrLiteral} rule
 *
 * @return {SeqRule}
 *
 */
function sep1(separator, rule) {
  return seq(rule, repeat(seq(separator, rule)));
}

/**
 * Creates a rule to match two or more of the rules separated by `separator`
 *
 * @param {RuleOrLiteral} separator
 *
 * @param {RuleOrLiteral} rules
 *
 * @return {SeqRule}
 */
function sep2(separator, rules) {
  return seq(rules, repeat1(seq(separator, rules)));
}
