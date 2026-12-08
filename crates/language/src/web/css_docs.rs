//! What the details panel says about a property of a stylesheet: one line on what it does, and
//! the syntax of the value it takes.
//!
//! The tables are plain text like those of `css_data`: a line is `name|text`. The properties
//! that come in families (the sides of a margin or a padding, the parts of a border) are not
//! listed one by one; their lines are made from the family and the side.
//!
//! The syntax is the one of the specifications, written in their notation: `|` is one of,
//! `[ ]` groups, `?` is optional, `{1,4}` is a count, `#` is a comma-separated list. A property
//! that has no line of its own in `SYNTAXES` takes the words of its table, which are all there
//! is to it.

use std::collections::HashMap;
use std::sync::OnceLock;

/// What each property does, in a line.
const DESCRIPTIONS: &str = "\
accent-color|Color that checkboxes, radio buttons and other controls use when they are on.
align-content|Spreads the lines of a flex or grid container along the cross axis when there is room left.
align-items|Aligns the items of a flex or grid container on the cross axis.
align-self|Aligns one item on the cross axis, overriding what its container says.
all|Sets every property of the element, except direction and custom properties, to one keyword.
anchor-name|Names an element so that others can be positioned against it.
animation|Shorthand for a keyframe animation: name, duration, timing, delay, repeats, direction and fill.
animation-composition|How the values of an animation combine with the ones the element already has.
animation-delay|How long to wait before an animation starts.
animation-direction|Whether an animation plays forwards, backwards or back and forth.
animation-duration|How long one cycle of an animation takes.
animation-fill-mode|Which styles the element keeps before an animation starts and after it ends.
animation-iteration-count|How many times an animation runs.
animation-name|The keyframes an animation plays.
animation-play-state|Runs or pauses an animation.
animation-timeline|What moves an animation along: the clock, a scroll position or how visible an element is.
animation-timing-function|The pace of an animation within each cycle.
appearance|Whether a control is drawn the way the system draws it, or as plain styled content.
aspect-ratio|The ratio of width to height that the box keeps when one of its sizes is automatic.
backdrop-filter|Applies effects such as blur to whatever shows through behind the element.
backface-visibility|Whether the back of a turned element is shown.
background|Shorthand for the background layers: image, position, size, repeat, attachment and boxes, with the color in the last layer.
background-attachment|Whether a background scrolls with the page, with the element or stays fixed.
background-blend-mode|How the layers of a background mix with each other and with its color.
background-clip|How far the background reaches: the border, the padding, the content or the text.
background-color|The color painted behind the content and the background images.
background-image|One or more images or gradients drawn behind the content.
background-origin|The box that the position of a background image is measured from.
background-position|Where a background image sits in its box.
background-position-x|The horizontal place of a background image.
background-position-y|The vertical place of a background image.
background-repeat|Whether and how a background image is tiled.
background-size|How large a background image is drawn.
block-size|The size of the box along the block axis, which is its height in horizontal text.
border|Shorthand for the width, style and color of all four borders.
border-collapse|Whether the borders of table cells are merged into one or kept apart.
border-color|The color of the four borders.
border-image|Draws an image or gradient as the border instead of a line style.
border-image-outset|How far a border image reaches out beyond the border box.
border-image-repeat|Whether the sides of a border image are stretched or tiled.
border-image-slice|Where the source of a border image is cut into its nine parts.
border-image-source|The image drawn as the border.
border-image-width|How wide the border image is drawn, apart from the border width.
border-radius|Rounds the corners of the box.
border-spacing|The gap between table cells whose borders are separate.
border-style|The line style of the four borders.
border-width|The thickness of the four borders.
bottom|How far a positioned box is from the bottom edge of its containing block.
box-decoration-break|Whether the border, padding and background are repeated on each piece of a box that is split by a line or column break.
box-shadow|Adds one or more shadows around the box, or inside it.
box-sizing|Whether width and height count the padding and border or only the content.
break-after|Whether a page, column or region break may or must come after the box.
break-before|Whether a page, column or region break may or must come before the box.
break-inside|Whether a page, column or region break may fall inside the box.
caption-side|Which side of its table a caption is put on.
caret-color|The color of the text cursor.
clear|Moves the box down past the floats on the given side.
clip|Crops an absolutely positioned box to a rectangle; clip-path replaces it.
clip-path|Shows only the part of the element that lies inside a shape.
clip-rule|Which parts of a self-crossing SVG shape count as inside when it clips.
color|The color of the text, and the value that currentcolor stands for.
color-interpolation|The color space SVG uses to blend gradients and animations.
color-scheme|The color schemes the element supports, so that the system colors in it can match.
column-count|The number of columns the content is laid out in.
column-fill|Whether the columns are filled evenly or one after the other.
column-gap|The space between columns, and between the columns of a grid or flex container.
column-rule|Shorthand for the line drawn between columns.
column-rule-color|The color of the line between columns.
column-rule-style|The line style between columns.
column-rule-width|The thickness of the line between columns.
column-span|Whether the element stretches across all columns of a multi-column container.
column-width|The ideal width of a column; as many fit as the space allows.
columns|Shorthand for the width and the count of columns.
contain|Promises that the element is independent of the rest of the page, so work on it can be skipped or limited.
contain-intrinsic-size|The size assumed for an element whose content is not rendered.
container|Shorthand for the name and the type of a query container.
container-name|Names a container so that queries can aim at it.
container-type|Makes the element a container that queries can ask about its size.
content|The text, image or counter that a pseudo-element shows.
content-visibility|Lets the browser skip rendering an element until it is needed.
counter-increment|Counts up the named counters on the element.
counter-reset|Creates counters, or sets them to a value.
counter-set|Sets counters to a value.
cursor|The shape of the pointer over the element.
cx|The horizontal center of an SVG circle or ellipse.
cy|The vertical center of an SVG circle or ellipse.
d|The outline of an SVG path.
direction|The direction text runs in: left to right or right to left.
display|How the box takes part in layout: its outer kind, such as block or inline, and how it lays out its children.
dominant-baseline|The baseline an SVG text is aligned by.
empty-cells|Whether borders and backgrounds of empty table cells are drawn.
fill|The paint inside an SVG shape.
fill-opacity|How opaque the fill of an SVG shape is.
fill-rule|Which areas of a self-crossing SVG shape are inside it.
filter|Applies effects such as blur or color changes to the element.
flex|Shorthand for how a flex item grows, shrinks and what size it starts from.
flex-basis|The size a flex item starts from, before the free space is shared.
flex-direction|Which way the items of a flex container run.
flex-flow|Shorthand for the direction and the wrapping of a flex container.
flex-grow|How big a share of the free space a flex item takes.
flex-shrink|How much a flex item gives up when the line is too short.
flex-wrap|Whether the items stay on one line or wrap onto more.
float|Takes the box out of the flow and puts it against a side, with text running around it.
flood-color|The color that the flood filter effects fill with.
flood-opacity|How opaque the flood color is.
font|Shorthand for the style, weight, size, line height and family of the font.
font-display|How a downloaded font is shown while it loads, in @font-face.
font-family|The fonts to use, in order of preference.
font-feature-settings|Turns OpenType features on or off by their four-letter names.
font-kerning|Whether the spacing adjustments for letter pairs in the font are used.
font-optical-sizing|Whether the font changes its shapes to suit the size it is shown at.
font-size|The size of the text.
font-size-adjust|Keeps the x-height the same across fonts, so a fallback does not look smaller or larger.
font-stretch|Picks a narrower or wider face of the font.
font-style|Upright, italic or slanted text.
font-synthesis|Whether the browser may make up a bold or italic face the font does not have.
font-variant|Shorthand for the alternate forms of glyphs, such as small capitals or ligatures.
font-variant-caps|Uses small capitals and similar forms.
font-variant-east-asian|Picks variants of East Asian glyphs.
font-variant-ligatures|Turns the joined forms of letter groups on or off.
font-variant-numeric|The style of figures, fractions and ordinal marks.
font-variant-position|Uses the subscript or superscript forms of glyphs.
font-variation-settings|Sets the axes of a variable font by their tags.
font-weight|How bold the text is.
forced-color-adjust|Whether the browser replaces colors when the system forces its own.
gap|Shorthand for the space between rows and between columns.
grid|Shorthand for the grid's rows, columns, areas and the way items are placed automatically.
grid-area|Puts an item in the grid by its lines or by the name of an area, in one value.
grid-auto-columns|The size of columns that the grid makes by itself.
grid-auto-flow|How items with no place of their own are put in the grid.
grid-auto-rows|The size of rows that the grid makes by itself.
grid-column|Shorthand for the lines where an item starts and ends in the columns.
grid-column-end|The column line where an item ends.
grid-column-gap|The older name of column-gap.
grid-column-start|The column line where an item starts.
grid-gap|The older name of gap.
grid-row|Shorthand for the lines where an item starts and ends in the rows.
grid-row-end|The row line where an item ends.
grid-row-gap|The older name of row-gap.
grid-row-start|The row line where an item starts.
grid-template|Shorthand for the rows, the columns and the named areas of a grid.
grid-template-areas|Names the areas of a grid with a picture made of words.
grid-template-columns|The lines and the sizes of the columns of a grid.
grid-template-rows|The lines and the sizes of the rows of a grid.
hanging-punctuation|Lets punctuation at the edge of a line hang outside the box.
height|The height of the box.
hyphenate-character|The mark shown where a word is broken by hyphenation.
hyphens|Whether words may be broken at hyphenation points.
image-orientation|Whether an image is turned according to its own orientation data.
image-rendering|The scaling method used for images.
inline-size|The size of the box along the inline axis, which is its width in horizontal text.
inset|Shorthand for the top, right, bottom and left offsets of a positioned box.
inset-block|The offsets of a positioned box at the start and the end of the block axis.
inset-block-end|The offset of a positioned box at the end of the block axis.
inset-block-start|The offset of a positioned box at the start of the block axis.
inset-inline|The offsets of a positioned box at the start and the end of the inline axis.
inset-inline-end|The offset of a positioned box at the end of the inline axis.
inset-inline-start|The offset of a positioned box at the start of the inline axis.
isolation|Whether the element makes a stacking context of its own, which keeps its blending to itself.
justify-content|Spreads the items along the main axis of a flex container, or the inline axis of a grid.
justify-items|Aligns the items of a grid in their cells along the inline axis.
justify-self|Aligns one item in its grid cell along the inline axis.
left|How far a positioned box is from the left edge of its containing block.
letter-spacing|Extra space between letters.
lighting-color|The color of the light of the lighting filter effects.
line-break|How strictly lines are broken, mostly for Chinese, Japanese and Korean text.
line-clamp|Cuts the text off after a number of lines and ends it with an ellipsis.
line-height|The height of a line of text.
list-style|Shorthand for the marker type, position and image of list items.
list-style-image|An image used as the marker of list items.
list-style-position|Whether the marker is outside the item's box or inside the text.
list-style-type|The kind of marker of list items, such as a disc or a number.
margin|Shorthand for the space outside the box on all four sides.
marker|Shorthand that puts the same marker at the start, the middle and the end of an SVG shape.
marker-end|The marker drawn at the end of an SVG shape.
marker-mid|The marker drawn at each inner vertex of an SVG shape.
marker-start|The marker drawn at the start of an SVG shape.
mask|Shorthand for hiding parts of the element with an image or a shape.
mask-clip|The box that the mask reaches to.
mask-composite|How the layers of a mask are combined.
mask-image|The image used as the mask.
mask-mode|Whether the mask uses the alpha or the brightness of its image.
mask-origin|The box the position of the mask is measured from.
mask-position|Where the mask image sits.
mask-repeat|Whether and how the mask image is tiled.
mask-size|How large the mask image is drawn.
mask-type|Whether an SVG mask uses the alpha or the brightness of its content.
max-block-size|The largest size of the box along the block axis.
max-height|The largest height of the box.
max-inline-size|The largest size of the box along the inline axis.
max-width|The largest width of the box.
min-block-size|The smallest size of the box along the block axis.
min-height|The smallest height of the box.
min-inline-size|The smallest size of the box along the inline axis.
min-width|The smallest width of the box.
mix-blend-mode|How the element blends with what is behind it.
object-fit|How an image or video is fitted into its box.
object-position|Where an image or video sits in its box.
offset|Shorthand for moving an element along a path.
offset-path|The path an element moves along.
opacity|How see-through the element and its content are.
order|The place of an item among its siblings in a flex or grid container.
orphans|The fewest lines left at the bottom of a page or column when a paragraph breaks.
outline|Shorthand for the width, style and color of the line drawn outside the border.
outline-color|The color of the outline.
outline-offset|The gap between the outline and the border edge.
outline-style|The line style of the outline.
outline-width|The thickness of the outline.
overflow|What happens to content that does not fit: shown, hidden, scrolled or clipped.
overflow-anchor|Whether the browser keeps the visible content in place when content above it changes.
overflow-block|What happens to content that overflows along the block axis.
overflow-clip-margin|How far past its box the content may be before it is clipped.
overflow-inline|What happens to content that overflows along the inline axis.
overflow-wrap|Whether a word that is too long for its line may be broken.
overflow-x|What happens to content that overflows horizontally.
overflow-y|What happens to content that overflows vertically.
overscroll-behavior|What happens when a scroll reaches the end: chain to the parent, stay or bounce.
overscroll-behavior-block|What happens when a scroll reaches the end along the block axis.
overscroll-behavior-inline|What happens when a scroll reaches the end along the inline axis.
overscroll-behavior-x|What happens when a horizontal scroll reaches the end.
overscroll-behavior-y|What happens when a vertical scroll reaches the end.
padding|Shorthand for the space between the content and the border on all four sides.
page-break-after|The older name of break-after.
page-break-before|The older name of break-before.
page-break-inside|The older name of break-inside.
paint-order|The order in which an SVG shape or text paints its fill, stroke and markers.
perspective|How far the viewer is from the page, which gives depth to the 3D transforms of the children.
perspective-origin|The point the viewer looks from, for perspective.
place-content|Shorthand for align-content and justify-content.
place-items|Shorthand for align-items and justify-items.
place-self|Shorthand for align-self and justify-self.
pointer-events|Whether the element reacts to the mouse, touch and pen.
position|How the box is positioned: in the flow, relative to itself, to its container, to the window or sticky.
position-anchor|The anchor element that a positioned box is placed against.
quotes|The quotation marks used for quotes in text.
r|The radius of an SVG circle.
resize|Whether the user can drag the element to resize it, and along which axes.
right|How far a positioned box is from the right edge of its containing block.
rotate|Turns the element by an angle, apart from transform.
row-gap|The space between rows, and between the rows of a flex container.
ruby-align|How the text of a ruby annotation is spread over its base.
ruby-position|Whether a ruby annotation goes above or below its base.
rx|The horizontal radius of an SVG ellipse or rounded rectangle.
ry|The vertical radius of an SVG ellipse or rounded rectangle.
scale|Resizes the element, apart from transform.
scroll-behavior|Whether scrolling to a place jumps or glides.
scroll-margin|Shorthand for the space kept around a snap or scroll target when it is scrolled to.
scroll-padding|Shorthand for the space kept free at the edges of a scroll container when it scrolls to a target.
scroll-snap-align|Which part of a child lines up with the snap area of its scroll container.
scroll-snap-stop|Whether a fast scroll may pass a snap position.
scroll-snap-type|How strictly a scroll container snaps to its children.
scroll-timeline|Shorthand for naming a scroll container's progress, to drive animations by it.
scrollbar-color|The colors of the scrollbar's thumb and track.
scrollbar-gutter|Whether room is kept for the scrollbar even when it is not shown.
scrollbar-width|How thick the scrollbar is.
shape-image-threshold|The alpha above which an image counts as part of its shape, for shape-outside.
shape-margin|The space between a float's shape and the text around it.
shape-outside|The shape that text wraps around beside a float.
shape-rendering|Whether SVG shapes are drawn smooth or crisp.
stop-color|The color of a stop of an SVG gradient.
stop-opacity|How opaque the color of a gradient stop is.
stroke|The paint of the outline of an SVG shape.
stroke-dasharray|The lengths of the dashes and the gaps of an SVG stroke.
stroke-dashoffset|Where in its pattern the dashes of an SVG stroke start.
stroke-linecap|The shape of the ends of an SVG stroke.
stroke-linejoin|The shape of the corners of an SVG stroke.
stroke-miterlimit|How long a sharp corner of an SVG stroke may stick out before it is cut.
stroke-opacity|How opaque the SVG stroke is.
stroke-width|The thickness of the SVG stroke.
tab-size|The width of a tab character.
table-layout|Whether table columns are sized by their content or by the first row.
text-align|How the lines of text are aligned horizontally.
text-align-last|How the last line of a block of text is aligned.
text-anchor|Which end of an SVG text is at its position.
text-combine-upright|Sets a few characters upright in a single character space in vertical text.
text-decoration|Shorthand for lines such as underline drawn on text: line, style, color and thickness.
text-decoration-color|The color of the lines drawn on text.
text-decoration-line|Which lines are drawn on text: under, over or through it.
text-decoration-skip-ink|Whether underlines leave gaps where they would touch the shapes of letters.
text-decoration-style|The style of the lines drawn on text: solid, double, dotted, dashed or wavy.
text-decoration-thickness|The thickness of the lines drawn on text.
text-emphasis|Shorthand for the marks put beside each character for emphasis.
text-emphasis-color|The color of the emphasis marks.
text-emphasis-position|Which side of the text the emphasis marks go on.
text-emphasis-style|The shape of the emphasis marks.
text-indent|The space before the first line of a block of text.
text-justify|How the space is spread when text is justified.
text-orientation|How characters are turned in vertical text.
text-overflow|How text that is cut off at the end of its box is shown, as a clip or an ellipsis.
text-rendering|What the browser favors when it draws text: speed, legibility or exact shapes.
text-shadow|Adds shadows to text.
text-size-adjust|Whether mobile browsers enlarge text by themselves.
text-transform|Changes the case of text without changing it in the document.
text-underline-offset|The distance of an underline from the text.
text-underline-position|Which side of the text an underline is drawn on.
text-wrap|Shorthand for whether text wraps and how its lines are balanced.
text-wrap-mode|Whether text wraps onto more lines.
text-wrap-style|How the line breaks of wrapped text are chosen.
top|How far a positioned box is from the top edge of its containing block.
touch-action|Which touch gestures the browser handles on the element.
transform|Moves, turns, resizes or skews the element.
transform-box|The box that the origin of a transform is measured in.
transform-origin|The point that transforms are done around.
transform-style|Whether the children of a transformed element live in 3D space or are flattened.
transition|Shorthand for animating a change of property values: which property, how long, pace and delay.
transition-behavior|Whether properties that change between discrete values are animated too.
transition-delay|How long to wait before a transition starts.
transition-duration|How long a transition takes.
transition-property|Which properties are animated when they change.
transition-timing-function|The pace of a transition.
translate|Moves the element, apart from transform.
unicode-bidi|How the mixed text directions in the element are handled.
user-select|Whether the user can select the text of the element.
vector-effect|Changes how an SVG shape is drawn after its transforms, such as keeping the stroke width.
vertical-align|How an inline box or table cell is aligned vertically.
view-timeline|Shorthand for naming how much of an element is in view, to drive animations by it.
view-transition-name|Names an element so that it takes part in a view transition on its own.
visibility|Whether the box is shown; a hidden box still takes its space.
white-space|Shorthand for how white space is collapsed and whether lines wrap.
white-space-collapse|How runs of white space and line breaks are collapsed.
widows|The fewest lines taken to the next page or column when a paragraph breaks.
width|The width of the box.
will-change|Tells the browser which properties are about to change, so it can prepare.
word-break|Where words may be broken to fit a line.
word-spacing|Extra space between words.
word-wrap|The older name of overflow-wrap.
writing-mode|Whether lines run horizontally or vertically, and which way the blocks follow.
x|The horizontal position of an SVG shape.
y|The vertical position of an SVG shape.
z-index|The stacking order of a positioned box: higher is in front.
zoom|Scales the element, as the browser's page zoom does.
-moz-appearance|Firefox's name of appearance.
-moz-osx-font-smoothing|How Firefox smooths text on macOS.
-webkit-appearance|The prefixed name of appearance.
-webkit-backdrop-filter|The prefixed name of backdrop-filter.
-webkit-box-orient|The axis along which the children of an old flexible box are laid out; used with line clamping.
-webkit-font-smoothing|How WebKit smooths text on macOS.
-webkit-line-clamp|The prefixed name of line-clamp, cutting text off after a number of lines.
-webkit-mask|The prefixed name of mask.
-webkit-overflow-scrolling|Whether touch scrolling in the element keeps its momentum on iOS.
-webkit-tap-highlight-color|The color of the flash a tap leaves on a link on mobile.
-webkit-text-fill-color|The fill color of text, apart from color.
-webkit-text-stroke|Shorthand for the width and the color of an outline around text.
-webkit-text-stroke-color|The color of the outline around text.
-webkit-text-stroke-width|The thickness of the outline around text.
-webkit-user-select|The prefixed name of user-select.
";

/// The syntax of the properties whose words in the tables do not tell it all: lengths that may
/// be a percentage, shorthands, and values with a shape of their own.
const SYNTAXES: &str = "\
all|initial | inherit | unset | revert | revert-layer
anchor-name|none | <name>#
animation|[ [ none | <name> ] || <time> || <easing> || <time> || [ infinite | <number> ] || <direction> || <fill-mode> || <play-state> ]#
animation-composition|[ replace | add | accumulate ]#
animation-delay|<time>#
animation-direction|[ normal | reverse | alternate | alternate-reverse ]#
animation-duration|[ auto | <time> ]#
animation-fill-mode|[ none | forwards | backwards | both ]#
animation-iteration-count|[ infinite | <number> ]#
animation-name|[ none | <name> ]#
animation-play-state|[ running | paused ]#
animation-timeline|[ auto | none | <name> | scroll() | view() ]#
animation-timing-function|<easing>#
aspect-ratio|auto || <ratio>
backdrop-filter|none | [ <filter-function> | url() ]+
background|[ <image> || <position> [ / <size> ]? || <repeat> || <attachment> || <box>{1,2} ]#
background-attachment|[ scroll | fixed | local ]#
background-blend-mode|<blend-mode>#
background-clip|[ <box> | text | border-area ]#
background-image|[ none | <image> ]#
background-origin|<box>#
background-position|<position>#
background-position-x|[ left | center | right | <length-percentage> ]#
background-position-y|[ top | center | bottom | <length-percentage> ]#
background-repeat|[ repeat-x | repeat-y | [ repeat | space | round | no-repeat ]{1,2} ]#
background-size|[ [ <length-percentage> | auto ]{1,2} | cover | contain ]#
block-size|auto | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
border|<line-width> || <line-style> || <color>
border-color|<color>{1,4}
border-image|<source> || <slice> [ / <width>? [ / <outset> ]? ]? || <repeat>
border-image-outset|[ <length> | <number> ]{1,4}
border-image-repeat|[ stretch | repeat | round | space ]{1,2}
border-image-slice|[ <number> | <percentage> ]{1,4} && fill?
border-image-width|[ <length-percentage> | <number> | auto ]{1,4}
border-radius|<length-percentage>{1,4} [ / <length-percentage>{1,4} ]?
border-spacing|<length>{1,2}
border-style|<line-style>{1,4}
border-width|<line-width>{1,4}
bottom|auto | <length-percentage>
box-shadow|none | [ inset? && <length>{2,4} && <color>? ]#
clip|auto | rect(<top>, <right>, <bottom>, <left>)
clip-path|none | <basic-shape> || <box> | url()
color-scheme|normal | [ light | dark | <name> ]+ && only?
column-count|auto | <integer>
column-gap|normal | <length-percentage>
column-rule|<line-width> || <line-style> || <color>
column-rule-style|<line-style>
column-rule-width|<line-width>
column-width|auto | <length>
columns|[ auto | <length> ] || [ auto | <integer> ]
contain|none | strict | content | [ [ size | inline-size ] || layout || style || paint ]
contain-intrinsic-size|[ auto? [ none | <length> ] ]{1,2}
container|<name> [ / <type> ]?
container-name|none | <name>+
content|normal | none | [ <string> | <image> | counter() | attr() | open-quote | close-quote | no-open-quote | no-close-quote ]+ [ / [ <string> | counter() ]+ ]?
counter-increment|none | [ <name> <integer>? ]+
counter-reset|none | [ <name> <integer>? ]+
counter-set|none | [ <name> <integer>? ]+
cursor|[ <url> [ <x> <y> ]? , ]* [ {words} ]
cx|<length-percentage>
cy|<length-percentage>
d|none | path(<string>)
fill|none | <color> | url() [ none | <color> ]? | context-fill | context-stroke
fill-opacity|<number> | <percentage>
filter|none | [ <filter-function> | url() ]+
flex|none | [ <number> <number>? || <basis> ]
flex-basis|auto | content | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
flex-flow|<direction> || <wrap>
flood-opacity|<number> | <percentage>
font|[ <style> || <variant> || <weight> || <stretch> ]? <size> [ / <line-height> ]? <family>#
font-family|[ <family-name> | serif | sans-serif | monospace | cursive | fantasy | system-ui | ui-serif | ui-sans-serif | ui-monospace | ui-rounded | emoji | math | fangsong ]#
font-feature-settings|normal | [ <string> [ <integer> | on | off ]? ]#
font-size|<absolute-size> | <relative-size> | <length-percentage> | math
font-size-adjust|none | [ ex-height | cap-height | ch-width | ic-width | ic-height ]? [ from-font | <number> ]
font-synthesis|none | [ weight || style || small-caps || position ]
font-variant|normal | none | [ <ligatures> || <caps> || <numeric> || <east-asian> || <position> ]
font-variant-east-asian|normal | [ <variant> || <width> || ruby ]
font-variant-ligatures|normal | none | [ <common> || <discretionary> || <historical> || <contextual> ]
font-variant-numeric|normal | [ <figure> || <spacing> || <fraction> || ordinal || slashed-zero ]
font-variation-settings|normal | [ <string> <number> ]#
gap|<length-percentage>{1,2}
grid|<grid-template> | <template-rows> / [ auto-flow && dense? ] <auto-columns>? | [ auto-flow && dense? ] <auto-rows>? / <template-columns>
grid-area|<grid-line> [ / <grid-line> ]{0,3}
grid-auto-columns|<track-size>+
grid-auto-flow|[ row | column ] || dense
grid-auto-rows|<track-size>+
grid-column|<grid-line> [ / <grid-line> ]?
grid-column-end|auto | <integer> | <name> | span <integer>
grid-column-gap|normal | <length-percentage>
grid-column-start|auto | <integer> | <name> | span <integer>
grid-gap|<length-percentage>{1,2}
grid-row|<grid-line> [ / <grid-line> ]?
grid-row-end|auto | <integer> | <name> | span <integer>
grid-row-gap|normal | <length-percentage>
grid-row-start|auto | <integer> | <name> | span <integer>
grid-template|none | [ <line-names>? <string> <track-size>? <line-names>? ]+ [ / <track-list> ]? | <track-list> / <track-list>
grid-template-areas|none | <string>+
grid-template-columns|none | <track-list> | subgrid
grid-template-rows|none | <track-list> | subgrid
hanging-punctuation|none | [ first || [ force-end | allow-end ] || last ]
height|auto | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
inline-size|auto | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
inset|[ auto | <length-percentage> ]{1,4}
inset-block|[ auto | <length-percentage> ]{1,2}
inset-block-end|auto | <length-percentage>
inset-block-start|auto | <length-percentage>
inset-inline|[ auto | <length-percentage> ]{1,2}
inset-inline-end|auto | <length-percentage>
inset-inline-start|auto | <length-percentage>
left|auto | <length-percentage>
letter-spacing|normal | <length>
line-clamp|none | <integer>
line-height|normal | <number> | <length-percentage>
list-style|<type> || <position> || <image>
list-style-image|none | <image>
margin|[ <length-percentage> | auto ]{1,4}
margin-block|[ <length-percentage> | auto ]{1,2}
margin-block-end|<length-percentage> | auto
margin-block-start|<length-percentage> | auto
margin-bottom|<length-percentage> | auto
margin-inline|[ <length-percentage> | auto ]{1,2}
margin-inline-end|<length-percentage> | auto
margin-inline-start|<length-percentage> | auto
margin-left|<length-percentage> | auto
margin-right|<length-percentage> | auto
margin-top|<length-percentage> | auto
mask|[ <image> || <position> [ / <size> ]? || <repeat> || <box>{1,2} || <composite> || <mode> || no-clip ]#
mask-clip|[ <box> | no-clip ]#
mask-composite|[ add | subtract | intersect | exclude ]#
mask-image|[ none | <image> ]#
mask-mode|[ alpha | luminance | match-source ]#
mask-origin|<box>#
mask-position|<position>#
mask-repeat|[ repeat-x | repeat-y | [ repeat | space | round | no-repeat ]{1,2} ]#
mask-size|[ [ <length-percentage> | auto ]{1,2} | cover | contain ]#
max-block-size|none | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
max-height|none | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
max-inline-size|none | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
max-width|none | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
min-block-size|auto | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
min-height|auto | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
min-inline-size|auto | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
min-width|auto | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
object-position|<position>
offset|[ <position> | auto ]? [ <path> [ <distance> || <rotate> ]? ]? [ / <anchor> ]?
opacity|<number> | <percentage>
order|<integer>
orphans|<integer>
outline|<color> || <line-style> || <line-width>
outline-offset|<length>
outline-width|<line-width>
overflow|[ visible | hidden | clip | scroll | auto ]{1,2}
overflow-clip-margin|<box>? || <length>
overscroll-behavior|[ contain | none | auto ]{1,2}
padding|<length-percentage>{1,4}
padding-block|<length-percentage>{1,2}
padding-block-end|<length-percentage>
padding-block-start|<length-percentage>
padding-bottom|<length-percentage>
padding-inline|<length-percentage>{1,2}
padding-inline-end|<length-percentage>
padding-inline-start|<length-percentage>
padding-left|<length-percentage>
padding-right|<length-percentage>
padding-top|<length-percentage>
paint-order|normal | [ fill || stroke || markers ]
perspective|none | <length>
perspective-origin|<position>
place-content|<align-content> <justify-content>?
place-items|<align-items> <justify-items>?
place-self|<align-self> <justify-self>?
quotes|auto | none | [ <string> <string> ]+
r|<length-percentage>
right|auto | <length-percentage>
rotate|none | <angle> | [ x | y | z | <number>{3} ] && <angle>
row-gap|normal | <length-percentage>
rx|auto | <length-percentage>
ry|auto | <length-percentage>
scale|none | [ <number> | <percentage> ]{1,3}
scroll-margin|<length>{1,4}
scroll-padding|[ auto | <length-percentage> ]{1,4}
scroll-snap-type|none | [ x | y | block | inline | both ] [ mandatory | proximity ]?
scroll-timeline|[ <name> <axis>? ]#
scrollbar-color|auto | <color>{2}
shape-image-threshold|<number> | <percentage>
shape-margin|<length-percentage>
shape-outside|none | <basic-shape> || <box> | <image>
stop-opacity|<number> | <percentage>
stroke|none | <color> | url() [ none | <color> ]? | context-fill | context-stroke
stroke-dasharray|none | [ <length-percentage> | <number> ]#
stroke-dashoffset|<length-percentage> | <number>
stroke-opacity|<number> | <percentage>
stroke-width|<length-percentage> | <number>
tab-size|<number> | <length>
text-decoration|<line> || <style> || <color> || <thickness>
text-decoration-line|none | [ underline || overline || line-through || blink ] | spelling-error | grammar-error
text-decoration-thickness|auto | from-font | <length-percentage>
text-emphasis|<style> || <color>
text-emphasis-position|[ over | under ] && [ right | left ]?
text-emphasis-style|none | [ filled | open ] || [ dot | circle | double-circle | triangle | sesame ] | <string>
text-indent|<length-percentage> && hanging? && each-line?
text-shadow|none | [ <color>? && <length>{2,3} ]#
text-transform|none | [ capitalize | uppercase | lowercase ] || full-width || full-size-kana
text-underline-offset|auto | <length-percentage>
text-underline-position|auto | [ from-font | under ] || [ left | right ]
top|auto | <length-percentage>
touch-action|auto | none | [ pan-x | pan-left | pan-right ] || [ pan-y | pan-up | pan-down ] || pinch-zoom | manipulation
transform|none | <transform-function>+
transform-origin|[ left | center | right | <length-percentage> ] [ top | center | bottom | <length-percentage> ]? <length>?
transition|[ [ none | <property> ] || <time> || <easing> || <time> || <behavior> ]#
transition-behavior|[ normal | allow-discrete ]#
transition-delay|<time>#
transition-duration|<time>#
transition-property|none | [ all | <property> ]#
transition-timing-function|<easing>#
translate|none | <length-percentage> [ <length-percentage> <length>? ]?
vertical-align|baseline | sub | super | text-top | text-bottom | middle | top | bottom | <length-percentage>
view-timeline|[ <name> <axis>? <inset>? ]#
view-transition-name|none | auto | <name>
widows|<integer>
width|auto | <length-percentage> | min-content | max-content | fit-content(<length-percentage>)
will-change|auto | [ scroll-position | contents | <property> ]#
word-spacing|normal | <length-percentage>
x|<length-percentage>
y|<length-percentage>
z-index|auto | <integer>
zoom|normal | reset | <number> | <percentage>
-webkit-mask|[ <image> || <position> [ / <size> ]? || <repeat> || <box>{1,2} || <composite> || <mode> || no-clip ]#
-webkit-text-stroke|<length> || <color>
-webkit-text-stroke-width|thin | medium | thick | <length>
";

/// The tables, each line read once.
struct Lines {
    descriptions: HashMap<&'static str, &'static str>,
    syntaxes: HashMap<&'static str, &'static str>,
}

fn lines() -> &'static Lines {
    static LINES: OnceLock<Lines> = OnceLock::new();
    LINES.get_or_init(|| {
        let read = |table: &'static str| {
            table
                .lines()
                .filter_map(|line| line.split_once('|'))
                .collect::<HashMap<_, _>>()
        };
        Lines {
            descriptions: read(DESCRIPTIONS),
            syntaxes: read(SYNTAXES),
        }
    })
}

/// The sides of a box, as the properties name them, and how a sentence says each.
const EDGES: [(&str, &str); 10] = [
    ("top", "the top edge"),
    ("right", "the right edge"),
    ("bottom", "the bottom edge"),
    ("left", "the left edge"),
    (
        "block",
        "both block edges (top and bottom in horizontal text)",
    ),
    (
        "block-start",
        "the block-start edge (the top in horizontal text)",
    ),
    (
        "block-end",
        "the block-end edge (the bottom in horizontal text)",
    ),
    (
        "inline",
        "both inline edges (left and right in horizontal text)",
    ),
    (
        "inline-start",
        "the inline-start edge (the left in left-to-right text)",
    ),
    (
        "inline-end",
        "the inline-end edge (the right in left-to-right text)",
    ),
];

/// The corners of a box with a rounding of their own, and how a sentence says each.
const CORNERS: [(&str, &str); 8] = [
    ("top-left", "top left"),
    ("top-right", "top right"),
    ("bottom-left", "bottom left"),
    ("bottom-right", "bottom right"),
    ("start-start", "block-start inline-start"),
    ("start-end", "block-start inline-end"),
    ("end-start", "block-end inline-start"),
    ("end-end", "block-end inline-end"),
];

/// The line for a property of a family that is not listed one by one: the sides of a margin, a
/// padding or a border, the parts of those of a border, and the rounding of the corners.
fn family(name: &str) -> Option<String> {
    let edge = |side: &str| {
        EDGES
            .iter()
            .find(|(key, _)| *key == side)
            .map(|(_, text)| *text)
    };
    if let Some(side) = name.strip_prefix("margin-") {
        return Some(format!("Space outside the box, at {}.", edge(side)?));
    }
    if let Some(side) = name.strip_prefix("padding-") {
        return Some(format!(
            "Space between the content and the border, at {}.",
            edge(side)?
        ));
    }
    if let Some(rest) = name.strip_prefix("border-") {
        if let Some(corner) = rest.strip_suffix("-radius") {
            let (_, text) = CORNERS.iter().find(|(key, _)| *key == corner)?;
            return Some(format!("Rounds the {text} corner of the box."));
        }
        let (side, part) = match rest.rsplit_once('-') {
            Some((side, part @ ("color" | "style" | "width"))) => (side, Some(part)),
            _ => (rest, None),
        };
        let at = edge(side)?;
        return Some(match part {
            Some(part) => format!("The {part} of the border at {at}."),
            None => format!("Shorthand for the width, style and color of the border at {at}."),
        });
    }
    None
}

/// The names that have a line of their own of the descriptions, for the tests.
#[cfg(test)]
pub(super) fn described() -> Vec<&'static str> {
    lines().descriptions.keys().copied().collect()
}

/// The names that have a line of their own of the syntaxes, for the tests.
#[cfg(test)]
pub(super) fn written() -> Vec<&'static str> {
    lines().syntaxes.keys().copied().collect()
}

/// The line that tells what the property `name` does, when it is known.
pub(super) fn description(name: &str) -> Option<String> {
    lines()
        .descriptions
        .get(name)
        .map(|text| (*text).to_owned())
        .or_else(|| family(name))
}

/// The syntax of the value of the property `name`, when the table says it more fully than the
/// words of the property do.
pub(super) fn syntax(name: &str) -> Option<&'static str> {
    if let Some(written) = lines().syntaxes.get(name) {
        return Some(written);
    }
    // The sides of a border and the corners of it, which are listed as a family.
    let rest = name.strip_prefix("border-")?;
    if let Some(corner) = rest.strip_suffix("-radius") {
        return CORNERS
            .iter()
            .any(|(key, _)| *key == corner)
            .then_some("<length-percentage>{1,2}");
    }
    let (side, part) = match rest.rsplit_once('-') {
        Some((side, "color")) => (side, "<color>"),
        Some((side, "style")) => (side, "<line-style>"),
        Some((side, "width")) => (side, "<line-width>"),
        _ => (rest, "<line-width> || <line-style> || <color>"),
    };
    EDGES.iter().any(|(key, _)| *key == side).then_some(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_is_described_by_its_side() {
        assert_eq!(
            description("margin-top").as_deref(),
            Some("Space outside the box, at the top edge.")
        );
        assert_eq!(
            description("border-inline-start-color").as_deref(),
            Some(
                "The color of the border at the inline-start edge (the left in left-to-right text)."
            )
        );
        assert_eq!(
            description("border-bottom-left-radius").as_deref(),
            Some("Rounds the bottom left corner of the box.")
        );
        assert_eq!(
            description("border-start-end-radius").as_deref(),
            Some("Rounds the block-start inline-end corner of the box.")
        );
        assert!(description("margin-sideways").is_none());
        assert!(description("nothing").is_none());
    }

    #[test]
    fn every_line_of_the_tables_has_a_name_and_a_text() {
        for table in [DESCRIPTIONS, SYNTAXES] {
            for line in table.lines() {
                let (name, text) = line.split_once('|').expect(line);
                assert!(!name.is_empty() && !text.trim().is_empty(), "{line}");
                assert_eq!(text, text.trim(), "{line}");
            }
        }
    }

    #[test]
    fn a_line_of_text_is_a_sentence_in_one_line() {
        for (name, text) in &lines().descriptions {
            assert!(text.ends_with('.'), "{name}: {text}");
            assert!(text.len() <= 130, "{name} is long: {text}");
            assert!(!text.contains(['`', '\\']), "{name}: {text}");
        }
    }
}
