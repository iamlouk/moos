-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextReplaceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{forall \(needle : Text\) -> forall \(replacement : Text\) -> forall \(haystack : Text\) -> Text}}
