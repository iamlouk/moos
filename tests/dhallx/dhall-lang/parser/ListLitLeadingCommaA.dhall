-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitLeadingCommaA.dhall | FileCheck %s

-- CHECK: {{\[x, y\]}}
