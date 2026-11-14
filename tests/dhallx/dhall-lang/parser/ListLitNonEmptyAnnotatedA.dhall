-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitNonEmptyAnnotatedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(\[x, y\] : List T\)}}
