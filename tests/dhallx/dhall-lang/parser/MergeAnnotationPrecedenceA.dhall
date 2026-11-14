-- RUN: %dhall --parse %lang/tests/parser/success/unit/MergeAnnotationPrecedenceA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{merge x y : t a}}
