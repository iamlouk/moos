-- RUN: %dhall --normalize %lang/tests/normalization/success/regression/TrickyBinderIdentityA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\[0, 1\]}}
