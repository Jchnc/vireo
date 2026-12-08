//! What the stylesheet completion knows by itself: the properties and the words they take, the
//! colors, the units, the at-rules, the pseudo-classes and the functions.
//!
//! The tables are plain text, one entry per line or one group per string, which the code reads
//! once, when the first completion is asked for. A property line is `name|words`: a word is a
//! keyword that is a value of the property, a `<kind>` says what else the property takes (a
//! color, a length, a number, a time, an angle, an image, an easing), a word that ends with `(`
//! is a function, and `+group` stands for the words of a group.

/// Words that every property takes.
pub(super) const GLOBALS: &str = "inherit initial unset revert revert-layer";

/// Groups of words that several properties share.
pub(super) const GROUPS: &[(&str, &str)] = &[
    (
        "line-style",
        "none hidden dotted dashed solid double groove ridge inset outset",
    ),
    ("line-width", "thin medium thick <length>"),
    (
        "align",
        "normal start end center flex-start flex-end self-start self-end stretch baseline first-baseline last-baseline safe unsafe",
    ),
    (
        "distribute",
        "space-between space-around space-evenly stretch",
    ),
    ("box", "border-box padding-box content-box"),
    (
        "size",
        "auto min-content max-content fit-content( stretch <length>",
    ),
    ("overflow", "visible hidden clip scroll auto"),
    ("position", "left center right top bottom <length>"),
    ("repeat", "repeat repeat-x repeat-y no-repeat space round"),
    (
        "track",
        "none auto repeat( minmax( fit-content( min-content max-content subgrid masonry <length>",
    ),
    (
        "blend",
        "normal multiply screen overlay darken lighten color-dodge color-burn hard-light soft-light difference exclusion hue saturation color luminosity",
    ),
    (
        "transforms",
        "none translate( translateX( translateY( translateZ( translate3d( scale( scaleX( scaleY( scale3d( rotate( rotateX( rotateY( rotateZ( rotate3d( skew( skewX( skewY( matrix( matrix3d( perspective(",
    ),
    (
        "filters",
        "none blur( brightness( contrast( drop-shadow( grayscale( hue-rotate( invert( opacity( saturate( sepia( url(",
    ),
    (
        "shapes",
        "none inset( circle( ellipse( polygon( path( url( margin-box border-box padding-box content-box",
    ),
];

/// The properties, with the words each takes.
pub(super) const PROPERTIES: &str = "\
accent-color|auto <color>
align-content|+align +distribute
align-items|+align anchor-center
align-self|auto +align anchor-center
all|
anchor-name|none
animation|<time> <easing> infinite alternate alternate-reverse reverse normal forwards backwards both running paused none
animation-composition|replace add accumulate
animation-delay|<time>
animation-direction|normal reverse alternate alternate-reverse
animation-duration|auto <time>
animation-fill-mode|none forwards backwards both
animation-iteration-count|infinite <number>
animation-name|none
animation-play-state|running paused
animation-timeline|auto none scroll( view(
animation-timing-function|<easing>
appearance|none auto menulist-button textfield
aspect-ratio|auto <number>
backdrop-filter|+filters
backface-visibility|visible hidden
background|<color> <image> none +repeat +position +box fixed local scroll cover contain auto
background-attachment|scroll fixed local
background-blend-mode|+blend
background-clip|+box text border-area
background-color|<color>
background-image|none <image>
background-origin|+box
background-position|+position
background-position-x|+position
background-position-y|+position
background-repeat|+repeat
background-size|auto cover contain <length>
block-size|+size
border|+line-style +line-width <color>
border-block|+line-style +line-width <color>
border-block-color|<color>
border-block-end|+line-style +line-width <color>
border-block-end-color|<color>
border-block-end-style|+line-style
border-block-end-width|+line-width
border-block-start|+line-style +line-width <color>
border-block-start-color|<color>
border-block-start-style|+line-style
border-block-start-width|+line-width
border-block-style|+line-style
border-block-width|+line-width
border-bottom|+line-style +line-width <color>
border-bottom-color|<color>
border-bottom-left-radius|<length>
border-bottom-right-radius|<length>
border-bottom-style|+line-style
border-bottom-width|+line-width
border-collapse|collapse separate
border-color|<color>
border-end-end-radius|<length>
border-end-start-radius|<length>
border-image|none <image> stretch repeat round space
border-image-outset|<number> <length>
border-image-repeat|stretch repeat round space
border-image-slice|fill <number>
border-image-source|none <image>
border-image-width|auto <number> <length>
border-inline|+line-style +line-width <color>
border-inline-color|<color>
border-inline-end|+line-style +line-width <color>
border-inline-end-color|<color>
border-inline-end-style|+line-style
border-inline-end-width|+line-width
border-inline-start|+line-style +line-width <color>
border-inline-start-color|<color>
border-inline-start-style|+line-style
border-inline-start-width|+line-width
border-inline-style|+line-style
border-inline-width|+line-width
border-left|+line-style +line-width <color>
border-left-color|<color>
border-left-style|+line-style
border-left-width|+line-width
border-radius|<length>
border-right|+line-style +line-width <color>
border-right-color|<color>
border-right-style|+line-style
border-right-width|+line-width
border-spacing|<length>
border-start-end-radius|<length>
border-start-start-radius|<length>
border-style|+line-style
border-top|+line-style +line-width <color>
border-top-color|<color>
border-top-left-radius|<length>
border-top-right-radius|<length>
border-top-style|+line-style
border-top-width|+line-width
border-width|+line-width
bottom|auto <length>
box-decoration-break|slice clone
box-shadow|none inset <color> <length>
box-sizing|border-box content-box
break-after|auto avoid always all avoid-page page left right recto verso avoid-column column avoid-region region
break-before|auto avoid always all avoid-page page left right recto verso avoid-column column avoid-region region
break-inside|auto avoid avoid-page avoid-column avoid-region
caption-side|top bottom block-start block-end inline-start inline-end
caret-color|auto <color>
clear|none left right both inline-start inline-end
clip|auto rect(
clip-path|+shapes
clip-rule|nonzero evenodd
color|<color>
color-interpolation|auto sRGB linearRGB
color-scheme|normal light dark only
column-count|auto <number>
column-fill|auto balance balance-all
column-gap|normal <length>
column-rule|+line-style +line-width <color>
column-rule-color|<color>
column-rule-style|+line-style
column-rule-width|+line-width
column-span|none all
column-width|auto <length>
columns|auto <number> <length>
contain|none strict content size inline-size layout style paint
contain-intrinsic-size|auto none <length>
container|none <length>
container-name|none
container-type|normal size inline-size scroll-state
content|none normal open-quote close-quote no-open-quote no-close-quote attr( counter( counters( url( image-set(
content-visibility|visible auto hidden
counter-increment|none
counter-reset|none
counter-set|none
cursor|auto default none context-menu help pointer progress wait cell crosshair text vertical-text alias copy move no-drop not-allowed grab grabbing all-scroll col-resize row-resize n-resize e-resize s-resize w-resize ne-resize nw-resize se-resize sw-resize ew-resize ns-resize nesw-resize nwse-resize zoom-in zoom-out url(
cx|<length>
cy|<length>
d|none path(
direction|ltr rtl
display|none block inline inline-block flex inline-flex grid inline-grid flow-root contents table inline-table table-row table-cell table-column table-caption table-row-group table-header-group table-footer-group table-column-group list-item ruby
dominant-baseline|auto text-bottom alphabetic ideographic middle central mathematical hanging text-top
empty-cells|show hide
fill|none <color> context-fill context-stroke url(
fill-opacity|<number>
fill-rule|nonzero evenodd
filter|+filters
flex|auto initial none <number> <length> content
flex-basis|auto content +size
flex-direction|row row-reverse column column-reverse
flex-flow|row row-reverse column column-reverse wrap nowrap wrap-reverse
flex-grow|<number>
flex-shrink|<number>
flex-wrap|nowrap wrap wrap-reverse
float|none left right inline-start inline-end
flood-color|<color>
flood-opacity|<number>
font|normal italic oblique bold bolder lighter small-caps xx-small x-small small medium large x-large xx-large larger smaller serif sans-serif monospace cursive fantasy system-ui ui-sans-serif ui-serif ui-monospace ui-rounded caption icon menu message-box small-caption status-bar <length> <number>
font-display|auto block swap fallback optional
font-family|serif sans-serif monospace cursive fantasy system-ui ui-sans-serif ui-serif ui-monospace ui-rounded emoji math fangsong
font-feature-settings|normal
font-kerning|auto normal none
font-optical-sizing|auto none
font-size|xx-small x-small small medium large x-large xx-large xxx-large larger smaller math <length>
font-size-adjust|none from-font <number>
font-stretch|normal ultra-condensed extra-condensed condensed semi-condensed semi-expanded expanded extra-expanded ultra-expanded
font-style|normal italic oblique
font-synthesis|none weight style small-caps position
font-variant|normal none small-caps all-small-caps petite-caps all-petite-caps unicase titling-caps
font-variant-caps|normal small-caps all-small-caps petite-caps all-petite-caps unicase titling-caps
font-variant-east-asian|normal ruby jis78 jis83 jis90 jis04 simplified traditional full-width proportional-width
font-variant-ligatures|normal none common-ligatures no-common-ligatures discretionary-ligatures no-discretionary-ligatures historical-ligatures no-historical-ligatures contextual no-contextual
font-variant-numeric|normal ordinal slashed-zero lining-nums oldstyle-nums proportional-nums tabular-nums diagonal-fractions stacked-fractions
font-variant-position|normal sub super
font-variation-settings|normal
font-weight|normal bold bolder lighter <number>
forced-color-adjust|auto none preserve-parent-color
gap|normal <length>
grid|none <number>
grid-area|auto span
grid-auto-columns|auto min-content max-content minmax( fit-content( <length>
grid-auto-flow|row column dense
grid-auto-rows|auto min-content max-content minmax( fit-content( <length>
grid-column|auto span
grid-column-end|auto span
grid-column-gap|normal <length>
grid-column-start|auto span
grid-gap|normal <length>
grid-row|auto span
grid-row-end|auto span
grid-row-gap|normal <length>
grid-row-start|auto span
grid-template|none subgrid
grid-template-areas|none
grid-template-columns|+track
grid-template-rows|+track
hanging-punctuation|none first force-end allow-end last
height|+size
hyphenate-character|auto
hyphens|none manual auto
image-orientation|from-image none flip
image-rendering|auto smooth high-quality crisp-edges pixelated
inline-size|+size
inset|auto <length>
inset-block|auto <length>
inset-block-end|auto <length>
inset-block-start|auto <length>
inset-inline|auto <length>
inset-inline-end|auto <length>
inset-inline-start|auto <length>
isolation|auto isolate
justify-content|+align +distribute left right
justify-items|+align left right legacy anchor-center
justify-self|auto +align left right anchor-center
left|auto <length>
letter-spacing|normal <length>
lighting-color|<color>
line-break|auto loose normal strict anywhere
line-clamp|none <number>
line-height|normal <number> <length>
list-style|none disc circle square decimal decimal-leading-zero lower-roman upper-roman lower-alpha upper-alpha lower-latin upper-latin lower-greek armenian georgian inside outside url(
list-style-image|none url( <image>
list-style-position|inside outside
list-style-type|none disc circle square decimal decimal-leading-zero lower-roman upper-roman lower-alpha upper-alpha lower-latin upper-latin lower-greek armenian georgian
margin|auto <length>
margin-block|auto <length>
margin-block-end|auto <length>
margin-block-start|auto <length>
margin-bottom|auto <length>
margin-inline|auto <length>
margin-inline-end|auto <length>
margin-inline-start|auto <length>
margin-left|auto <length>
margin-right|auto <length>
margin-top|auto <length>
marker|none url(
marker-end|none url(
marker-mid|none url(
marker-start|none url(
mask|none <image> +repeat +position +box cover contain luminance alpha add subtract intersect exclude
mask-clip|+box no-clip
mask-composite|add subtract intersect exclude
mask-image|none <image>
mask-mode|alpha luminance match-source
mask-origin|+box
mask-position|+position
mask-repeat|+repeat
mask-size|auto cover contain <length>
mask-type|alpha luminance
max-block-size|none +size
max-height|none +size
max-inline-size|none +size
max-width|none +size
min-block-size|+size
min-height|+size
min-inline-size|+size
min-width|+size
mix-blend-mode|+blend plus-lighter
object-fit|fill contain cover none scale-down
object-position|+position
offset|none auto
offset-path|none ray( path( url(
opacity|<number>
order|<number>
orphans|<number>
outline|+line-style +line-width <color> auto invert
outline-color|<color> invert
outline-offset|<length>
outline-style|auto +line-style
outline-width|+line-width
overflow|+overflow overlay
overflow-anchor|auto none
overflow-block|+overflow
overflow-clip-margin|<length> +box
overflow-inline|+overflow
overflow-wrap|normal break-word anywhere
overflow-x|+overflow
overflow-y|+overflow
overscroll-behavior|auto contain none
overscroll-behavior-block|auto contain none
overscroll-behavior-inline|auto contain none
overscroll-behavior-x|auto contain none
overscroll-behavior-y|auto contain none
padding|<length>
padding-block|<length>
padding-block-end|<length>
padding-block-start|<length>
padding-bottom|<length>
padding-inline|<length>
padding-inline-end|<length>
padding-inline-start|<length>
padding-left|<length>
padding-right|<length>
padding-top|<length>
page-break-after|auto always avoid left right
page-break-before|auto always avoid left right
page-break-inside|auto avoid
paint-order|normal fill stroke markers
perspective|none <length>
perspective-origin|+position
place-content|+align +distribute
place-items|+align
place-self|auto +align
pointer-events|auto none visiblePainted visibleFill visibleStroke visible painted fill stroke all
position|static relative absolute fixed sticky
position-anchor|auto
quotes|auto none
r|<length>
resize|none both horizontal vertical block inline
right|auto <length>
rotate|none <angle>
row-gap|normal <length>
ruby-align|start center space-between space-around
ruby-position|over under alternate
rx|auto <length>
ry|auto <length>
scale|none <number>
scroll-behavior|auto smooth
scroll-margin|<length>
scroll-padding|auto <length>
scroll-snap-align|none start end center
scroll-snap-stop|normal always
scroll-snap-type|none x y block inline both mandatory proximity
scroll-timeline|none
scrollbar-color|auto <color>
scrollbar-gutter|auto stable both-edges
scrollbar-width|auto thin none
shape-image-threshold|<number>
shape-margin|<length>
shape-outside|+shapes
shape-rendering|auto optimizeSpeed crispEdges geometricPrecision
stop-color|<color>
stop-opacity|<number>
stroke|none <color> context-fill context-stroke url(
stroke-dasharray|none <length>
stroke-dashoffset|<length>
stroke-linecap|butt round square
stroke-linejoin|miter round bevel arcs miter-clip
stroke-miterlimit|<number>
stroke-opacity|<number>
stroke-width|<length>
tab-size|<number> <length>
table-layout|auto fixed
text-align|start end left right center justify justify-all match-parent
text-align-last|auto start end left right center justify match-parent
text-anchor|start middle end
text-combine-upright|none all digits
text-decoration|none underline overline line-through blink solid double dotted dashed wavy <color> from-font
text-decoration-color|<color>
text-decoration-line|none underline overline line-through blink spelling-error grammar-error
text-decoration-skip-ink|auto none all
text-decoration-style|solid double dotted dashed wavy
text-decoration-thickness|auto from-font <length>
text-emphasis|none filled open dot circle double-circle triangle sesame <color>
text-emphasis-color|<color>
text-emphasis-position|over under left right
text-emphasis-style|none filled open dot circle double-circle triangle sesame
text-indent|each-line hanging <length>
text-justify|auto none inter-word inter-character
text-orientation|mixed upright sideways
text-overflow|clip ellipsis
text-rendering|auto optimizeSpeed optimizeLegibility geometricPrecision
text-shadow|none <color> <length>
text-size-adjust|none auto
text-transform|none capitalize uppercase lowercase full-width full-size-kana math-auto
text-underline-offset|auto <length>
text-underline-position|auto from-font under left right
text-wrap|wrap nowrap balance stable pretty
text-wrap-mode|wrap nowrap
text-wrap-style|auto balance stable pretty
top|auto <length>
touch-action|auto none pan-x pan-left pan-right pan-y pan-up pan-down pinch-zoom manipulation
transform|+transforms
transform-box|content-box border-box fill-box stroke-box view-box
transform-origin|+position
transform-style|flat preserve-3d
transition|all none <time> <easing> allow-discrete normal
transition-behavior|normal allow-discrete
transition-delay|<time>
transition-duration|<time>
transition-property|all none
transition-timing-function|<easing>
translate|none <length>
unicode-bidi|normal embed isolate bidi-override isolate-override plaintext
user-select|auto none text all contain
vector-effect|none non-scaling-stroke
vertical-align|baseline sub super text-top text-bottom middle top bottom <length>
view-timeline|none
view-transition-name|none auto
visibility|visible hidden collapse
white-space|normal nowrap pre pre-wrap pre-line break-spaces
white-space-collapse|collapse preserve preserve-breaks preserve-spaces break-spaces
widows|<number>
width|+size
will-change|auto scroll-position contents transform opacity
word-break|normal break-all keep-all break-word
word-spacing|normal <length>
word-wrap|normal break-word anywhere
writing-mode|horizontal-tb vertical-rl vertical-lr sideways-rl sideways-lr
x|<length>
y|<length>
z-index|auto <number>
zoom|normal reset <number>
-moz-appearance|none auto textfield
-moz-osx-font-smoothing|auto grayscale
-webkit-appearance|none auto textfield
-webkit-backdrop-filter|+filters
-webkit-box-orient|horizontal vertical
-webkit-font-smoothing|auto none antialiased subpixel-antialiased
-webkit-line-clamp|none <number>
-webkit-mask|none <image> +repeat +position
-webkit-overflow-scrolling|auto touch
-webkit-tap-highlight-color|<color>
-webkit-text-fill-color|<color>
-webkit-text-stroke|<color> <length>
-webkit-text-stroke-color|<color>
-webkit-text-stroke-width|<length>
-webkit-user-select|auto none text all
";

/// The named colors.
pub(super) const COLORS: &str = "\
aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet \
brown burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan \
darkblue darkcyan darkgoldenrod darkgray darkgreen darkgrey darkkhaki darkmagenta darkolivegreen \
darkorange darkorchid darkred darksalmon darkseagreen darkslateblue darkslategray darkslategrey \
darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick floralwhite \
forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew \
hotpink indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue \
lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon \
lightseagreen lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime \
limegreen linen magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple \
mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred midnightblue \
mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid \
palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum \
powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen \
seashell sienna silver skyblue slateblue slategray slategrey snow springgreen steelblue tan teal \
thistle tomato turquoise violet wheat white whitesmoke yellow yellowgreen \
transparent currentcolor";

/// The functions that make a color.
pub(super) const COLOR_FUNCTIONS: &str =
    "rgb( rgba( hsl( hsla( hwb( lab( lch( oklab( oklch( color( color-mix( light-dark(";

/// The functions that make an image.
pub(super) const IMAGE_FUNCTIONS: &str = "url( linear-gradient( radial-gradient( conic-gradient( repeating-linear-gradient( repeating-radial-gradient( repeating-conic-gradient( image-set( element(";

/// The easing words and functions.
pub(super) const EASINGS: &str =
    "ease ease-in ease-out ease-in-out linear step-start step-end cubic-bezier( steps( linear(";

/// The functions that any value may use.
pub(super) const VALUE_FUNCTIONS: &str = "calc( min( max( clamp( var( env( attr( abs( sign( round( mod( rem( sin( cos( tan( asin( acos( atan( atan2( pow( sqrt( hypot( log( exp(";

/// The units, with what each measures.
pub(super) const LENGTH_UNITS: &str = "px em rem % vh vw vmin vmax dvh dvw svh svw lvh lvw ch ex lh rlh cap ic cm mm in pt pc q cqw cqh cqi cqb cqmin cqmax";
pub(super) const TIME_UNITS: &str = "s ms";
pub(super) const ANGLE_UNITS: &str = "deg rad grad turn";
pub(super) const OTHER_UNITS: &str = "fr dpi dppx dpcm x hz khz";

/// At-rules of CSS.
pub(super) const AT_RULES: &str = "@charset @container @counter-style @font-face @font-feature-values @font-palette-values @import @keyframes @layer @media @namespace @page @position-try @property @scope @starting-style @supports @view-transition";

/// At-rules that Sass adds.
pub(super) const SASS_AT_RULES: &str = "@use @forward @mixin @include @function @return @if @else @each @for @while @extend @at-root @debug @warn @error @content";

/// At-rules that Less adds.
pub(super) const LESS_AT_RULES: &str = "@plugin";

/// Pseudo-classes; a word that ends with `(` takes arguments.
pub(super) const PSEUDO_CLASSES: &str = "active any-link autofill checked default defined dir( disabled empty enabled first first-child first-of-type focus focus-visible focus-within fullscreen has( host host( host-context( hover in-range indeterminate invalid is( lang( last-child last-of-type left link modal not( nth-child( nth-last-child( nth-last-of-type( nth-of-type( only-child only-of-type optional out-of-range paused picture-in-picture placeholder-shown playing popover-open read-only read-write required right root scope state( target target-within user-invalid user-valid valid visited where(";

/// Pseudo-elements; a word that ends with `(` takes arguments.
pub(super) const PSEUDO_ELEMENTS: &str = "after backdrop before cue file-selector-button first-letter first-line grammar-error marker part( placeholder selection slotted( spelling-error target-text view-transition view-transition-group( view-transition-image-pair( view-transition-new( view-transition-old(";

/// Media types and the words that join a query.
pub(super) const MEDIA_WORDS: &str = "all screen print speech and not only or";

/// Media features, to be written inside parentheses.
pub(super) const MEDIA_FEATURES: &str = "any-hover any-pointer aspect-ratio color color-gamut display-mode forced-colors height hover inline-size max-aspect-ratio max-height max-resolution max-width min-aspect-ratio min-height min-resolution min-width orientation overflow-block overflow-inline pointer prefers-color-scheme prefers-contrast prefers-reduced-data prefers-reduced-motion prefers-reduced-transparency resolution scripting update video-dynamic-range width";

/// The words that some media features take.
pub(super) const MEDIA_VALUES: &[(&str, &str)] = &[
    ("prefers-color-scheme", "light dark"),
    ("prefers-reduced-motion", "no-preference reduce"),
    ("prefers-contrast", "no-preference more less custom"),
    ("orientation", "portrait landscape"),
    ("hover", "none hover"),
    ("any-hover", "none hover"),
    ("pointer", "none coarse fine"),
    ("any-pointer", "none coarse fine"),
    (
        "display-mode",
        "fullscreen standalone minimal-ui browser picture-in-picture",
    ),
    ("forced-colors", "none active"),
    ("scripting", "none initial-only enabled"),
    ("update", "none slow fast"),
];

/// Functions of Sass that are there without a module.
pub(super) const SCSS_FUNCTIONS: &str = "darken( lighten( saturate( desaturate( adjust-hue( complement( invert( grayscale( opacify( transparentize( fade-in( fade-out( mix( adjust-color( scale-color( change-color( red( green( blue( hue( saturation( lightness( alpha( opacity( map-get( map-merge( map-remove( map-keys( map-values( map-has-key( nth( set-nth( join( append( zip( index( list-separator( length( percentage( round( ceil( floor( abs( min( max( random( unit( unitless( comparable( str-length( str-slice( str-index( str-insert( to-upper-case( to-lower-case( unique-id( quote( unquote( inspect( type-of( feature-exists( variable-exists( global-variable-exists( function-exists( mixin-exists( call( get-function( if( selector-nest( selector-append( selector-extend( selector-replace( selector-unify( is-superselector( simple-selectors( selector-parse( math.div( math.floor( math.ceil( math.round( math.abs( math.min( math.max( math.percentage( math.pow( math.sqrt( math.clamp( math.unit( math.is-unitless( math.random( map.get( map.set( map.merge( map.has-key( map.keys( map.values( map.remove( map.deep-merge( list.nth( list.append( list.join( list.length( list.index( list.separator( list.zip( string.index( string.length( string.slice( string.insert( string.quote( string.unquote( string.to-upper-case( string.to-lower-case( string.unique-id( color.adjust( color.scale( color.change( color.mix( color.red( color.green( color.blue( color.lightness( color.saturation( color.hue( color.alpha( color.complement( color.invert( color.grayscale( meta.type-of( meta.inspect( meta.call( meta.get-function( meta.load-css( meta.mixin-exists( meta.function-exists( meta.variable-exists(";

/// Functions of Less.
pub(super) const LESS_FUNCTIONS: &str = "lighten( darken( saturate( desaturate( fadein( fadeout( fade( spin( mix( tint( shade( greyscale( contrast( hsl( hsla( hsv( hsva( argb( color( hue( saturation( lightness( hsvhue( hsvsaturation( hsvvalue( red( green( blue( alpha( luma( luminance( percentage( unit( ceil( floor( round( sqrt( abs( sin( asin( cos( acos( tan( atan( pi( pow( mod( min( max( convert( e( escape( length( extract( range( each( if( boolean( isnumber( isstring( iscolor( iskeyword( isurl( ispixel( isem( ispercentage( isunit( isruleset( isdefined( image-size( image-width( image-height( data-uri( svg-gradient( replace( default(";
