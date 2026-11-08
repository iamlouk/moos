-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitNonEmptyAnnotatedA.dhall | FileCheck %s

-- CHECK: {{\(\[x, y\] : List T\)}}
