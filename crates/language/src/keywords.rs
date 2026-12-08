//! The words a language reserves, for the completions that are offered when no language
//! server has the document: what is typed is completed with these and with the words of the
//! text itself.

/// What JavaScript, TypeScript and the languages built on them reserve.
const JAVASCRIPT: &str = "async await break case catch class const continue debugger default \
    delete do else export extends false finally for from function if import in instanceof let new \
    null of return static super switch this throw true try typeof undefined var void while with \
    yield";

/// What TypeScript adds to JavaScript.
const TYPESCRIPT: &str = "abstract any as asserts bigint boolean declare enum implements \
    infer interface is keyof module namespace never number object override private protected \
    public readonly satisfies string symbol type unique unknown";

/// The words of `language` in the order they are written here, or none for a language that
/// reserves none or that is not known. The name is the one the language is listed under, in
/// any case.
pub fn keywords(language: &str) -> impl Iterator<Item = &'static str> {
    let language = language.to_ascii_lowercase();
    let (first, second) = common(&language)
        .or_else(|| scripting(&language))
        .or_else(|| configuration(&language))
        .unwrap_or(("", ""));
    first.split_whitespace().chain(second.split_whitespace())
}

/// The words of the languages that most programs are written in, by the name in lower case.
fn common(language: &str) -> Option<(&'static str, &'static str)> {
    Some(match language {
        "rust" => (
            "as async await break const continue crate dyn else enum extern false fn for if impl \
             in let loop match mod move mut pub ref return self Self static struct super trait \
             true type unsafe use where while",
            "",
        ),
        "javascript" => (JAVASCRIPT, ""),
        "typescript" | "tsx" => (JAVASCRIPT, TYPESCRIPT),
        "python" => (
            "and as assert async await break class continue def del elif else except False \
             finally for from global if import in is lambda None nonlocal not or pass raise \
             return True try while with yield match case self print len range",
            "",
        ),
        "go" => (
            "break case chan const continue default defer else fallthrough for func go goto if \
             import interface map package range return select struct switch type var true false \
             nil iota",
            "append cap clear close copy delete len make max min new panic print println \
             recover bool byte error float32 float64 int int8 int16 int32 int64 rune string \
             uint uint8 uint16 uint32 uint64 uintptr any comparable",
        ),
        "java" => (
            "abstract assert boolean break byte case catch char class const continue default do \
             double else enum extends final finally float for goto if implements import \
             instanceof int interface long native new package private protected public record \
             return sealed short static strictfp super switch synchronized this throw throws \
             transient try var void volatile while yield true false null permits",
            "",
        ),
        "kotlin" => (
            "abstract annotation as break by catch class companion const constructor continue \
             crossinline data do else enum expect external false final finally for fun get if \
             import in infix init inline inner interface internal is it lateinit lazy noinline \
             null object open operator out override package private protected public reified \
             return sealed set super suspend tailrec this throw true try typealias val var \
             vararg when where while",
            "",
        ),
        _ => return None,
    })
}

/// The words of the other languages, by the name in lower case.
fn scripting(language: &str) -> Option<(&'static str, &'static str)> {
    Some(match language {
        "c" => (
            "auto break case char const continue default do double else enum extern float for \
             goto if inline int long register restrict return short signed sizeof static struct \
             switch typedef union unsigned void volatile while bool true false NULL \
             #define #elif #else #endif #error #if #ifdef #ifndef #include #pragma #undef",
            "",
        ),
        "c++" => (
            "alignas alignof auto bool break case catch char class concept const consteval \
             constexpr constinit const_cast continue co_await co_return co_yield decltype \
             default delete do double dynamic_cast else enum explicit export extern false float \
             for friend goto if inline int long mutable namespace new noexcept nullptr operator \
             override private protected public register reinterpret_cast requires return short \
             signed sizeof static static_assert static_cast struct switch template this \
             thread_local throw true try typedef typeid typename union unsigned using virtual \
             void volatile while",
            "#define #elif #else #endif #error #if #ifdef #ifndef #include #pragma #undef",
        ),
        "c#" => (
            "abstract as async await base bool break byte case catch char checked class const \
             continue decimal default delegate do double else enum event explicit extern false \
             finally fixed float for foreach goto if implicit in init int interface internal is \
             lock long namespace new null object operator out override params partial private \
             protected public readonly record ref required return sbyte sealed short sizeof \
             stackalloc static string struct switch this throw true try typeof uint ulong \
             unchecked unsafe ushort using var virtual void volatile when where while with yield",
            "",
        ),
        "php" => (
            "abstract and array as break callable case catch class clone const continue declare \
             default do echo else elseif empty enddeclare endfor endforeach endif endswitch \
             endwhile enum extends false final finally fn for foreach function global goto if \
             implements include include_once instanceof insteadof interface isset list match \
             namespace new null or print private protected public readonly require require_once \
             return static switch throw trait true try unset use var while xor yield",
            "",
        ),
        "ruby" => (
            "alias and begin BEGIN break case class def defined? do else elsif end END ensure \
             false for if in module next nil not or redo rescue retry return self super then \
             true undef unless until when while yield attr_accessor attr_reader attr_writer \
             include extend require require_relative private protected public lambda proc puts",
            "",
        ),
        "swift" => (
            "actor any as associatedtype async await break case catch class continue default \
             defer deinit do else enum extension fallthrough false fileprivate final for func \
             guard if import in indirect init inout internal is lazy let nil nonisolated open \
             operator override private protocol public repeat rethrows return self Self some \
             static struct subscript super switch throw throws true try typealias var weak where \
             while",
            "",
        ),
        "dart" => (
            "abstract as assert async await base break case catch class const continue \
             covariant default deferred do dynamic else enum export extends extension external \
             factory false final finally for Function get hide if implements import in \
             interface is late library mixin new null on operator part required rethrow return \
             sealed set show static super switch sync this throw true try typedef var void when \
             while with yield",
            "",
        ),
        "lua" | "luau" => (
            "and break do else elseif end false for function goto if in local nil not or repeat \
             return then true until while",
            "continue export type",
        ),
        "bash" => (
            "case coproc declare do done elif else esac exit export fi for function if in local \
             readonly return select set shift source then time trap unset until while echo cd \
             eval exec read test",
            "",
        ),
        "powershell" => (
            "begin break catch class continue data define do dynamicparam else elseif end enum \
             exit filter finally for foreach from function if in param process return switch \
             throw trap try until using var while workflow $true $false $null",
            "Get-ChildItem Get-Content Get-Item Get-Process Set-Content Set-Location Select-Object \
             Where-Object ForEach-Object Write-Host Write-Output Write-Error Invoke-Command \
             Invoke-WebRequest Import-Module New-Item Remove-Item Test-Path",
        ),
        "sql" => (
            "ADD ALL ALTER AND AS ASC BEGIN BETWEEN BY CASE CHECK COLUMN COMMIT CONSTRAINT \
             CREATE CROSS DATABASE DEFAULT DELETE DESC DISTINCT DROP ELSE END EXISTS FOREIGN \
             FROM FULL GROUP HAVING IN INDEX INNER INSERT INTO IS JOIN KEY LEFT LIKE LIMIT NOT \
             NULL OFFSET ON OR ORDER OUTER PRIMARY REFERENCES RIGHT ROLLBACK SELECT SET TABLE \
             THEN TRANSACTION TRUNCATE UNION UNIQUE UPDATE VALUES VIEW WHEN WHERE WITH",
            "COUNT SUM AVG MIN MAX COALESCE CAST NOW",
        ),
        _ => return None,
    })
}

/// The words of the files that configure things, by the name in lower case.
fn configuration(language: &str) -> Option<(&'static str, &'static str)> {
    Some(match language {
        "dockerfile" => (
            "ADD ARG CMD COPY ENTRYPOINT ENV EXPOSE FROM HEALTHCHECK LABEL MAINTAINER ONBUILD \
             RUN SHELL STOPSIGNAL USER VOLUME WORKDIR AS",
            "",
        ),
        "makefile" => (
            "define else endef endif export ifdef ifeq ifndef ifneq include override private \
             sinclude undefine unexport vpath .PHONY .DEFAULT .SUFFIXES",
            "",
        ),
        "json" | "jsonc" | "toml" | "yaml" => ("true false null", ""),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::keywords;

    #[test]
    fn a_language_lists_the_words_it_reserves() {
        assert!(keywords("Rust").any(|word| word == "impl"));
        assert!(keywords("python").any(|word| word == "lambda"));
        assert!(keywords("C#").any(|word| word == "namespace"));
        assert!(keywords("SQL").any(|word| word == "SELECT"));
    }

    #[test]
    fn typescript_has_what_javascript_has_and_more() {
        assert!(keywords("TypeScript").any(|word| word == "function"));
        assert!(keywords("TypeScript").any(|word| word == "interface"));
        assert!(keywords("JavaScript").all(|word| word != "interface"));
        assert!(keywords("TSX").any(|word| word == "interface"));
    }

    #[test]
    fn a_language_without_words_lists_none() {
        assert_eq!(keywords("Markdown").count(), 0);
        assert_eq!(keywords("nothing at all").count(), 0);
    }

    #[test]
    fn no_word_is_listed_twice_for_a_language() {
        for language in [
            "Rust",
            "JavaScript",
            "TypeScript",
            "Python",
            "Go",
            "Java",
            "Kotlin",
            "C",
            "C++",
            "C#",
            "PHP",
            "Ruby",
            "Swift",
            "Dart",
            "Lua",
            "Bash",
            "PowerShell",
            "SQL",
            "Dockerfile",
            "Makefile",
        ] {
            let mut seen = std::collections::HashSet::new();
            for word in keywords(language) {
                assert!(seen.insert(word), "{language} lists {word} twice");
            }
        }
    }
}
