/* mooskid — moos(k) custom clang-tidy module (host tool, built by
 * `make tidy-plugin`, loaded by `make tidy` via clang-tidy --load).
 *
 * Check mooskid-mouk-no-block-context: flags calls to functions annotated
 * MOOSK_MAY_BLOCK (annotate("moosk_may_block"), see lib/moosk/moosk/attrs.hh)
 * when the lexically enclosing function must never block:
 *   - it is annotated MOOSK_NO_BLOCK (annotate("moosk_no_block")), or
 *   - it is annotated MOOSK_REQUIRES(sched_lock), or
 *   - it is listed as a no-block root in the list file (irq handlers,
 *     timer tick, per-cpu idle task, ...).
 * Known-clean call sites are ratcheted away via the [allow] section of the
 * same list file. See README.md in this directory for the file format.
 *
 * First cut (design: moos/scratch/r2-g-sched.md section 3): only direct
 * calls are matched, and only the lexically enclosing function is
 * inspected (no transitive caller analysis yet).
 */
#include "clang-tidy/ClangTidy.h"
#include "clang-tidy/ClangTidyCheck.h"
#include "clang-tidy/ClangTidyModule.h"
#include "clang/AST/ASTContext.h"
#include "clang/AST/Attr.h"
#include "clang/ASTMatchers/ASTMatchFinder.h"
#include "clang/Basic/SourceManager.h"
#include "llvm/ADT/SmallString.h"
#include "llvm/ADT/StringRef.h"
#include "llvm/Support/Registry.h"
#include "llvm/Support/raw_ostream.h"
#include <fstream>
#include <string>
#include <vector>

using namespace clang::ast_matchers;

namespace clang::tidy::mooskid {
namespace {

constexpr llvm::StringRef MayBlockAnnotation = "moosk_may_block";
constexpr llvm::StringRef NoBlockAnnotation = "moosk_no_block";
constexpr llvm::StringRef SchedLockCapability = "sched_lock";

bool hasAnnotate(const FunctionDecl *FD, llvm::StringRef Want) {
  if (!FD)
    return false;
  for (const auto *A : FD->getCanonicalDecl()->specific_attrs<AnnotateAttr>())
    if (A->getAnnotation() == Want)
      return true;
  return false;
}

bool requiresSchedLock(const FunctionDecl *FD, const LangOptions &LO) {
  for (const auto *A
       : FD->getCanonicalDecl()->specific_attrs<RequiresCapabilityAttr>())
    for (const Expr *Arg : A->args()) {
      llvm::SmallString<64> Printed;
      llvm::raw_svector_ostream OS(Printed);
      Arg->IgnoreParenImpCasts()->printPretty(OS, nullptr, PrintingPolicy(LO));
      if (OS.str().contains(SchedLockCapability))
        return true;
    }
  return false;
}

/* List entries are exact qualified names; a single '*' acts as a wildcard
 * (e.g. "*_isr" matches any function whose name ends in _isr). */
bool wildcardMatch(llvm::StringRef Entry, llvm::StringRef Name) {
  size_t Star = Entry.find('*');
  if (Star == llvm::StringRef::npos)
    return Entry == Name;
  llvm::StringRef Before = Entry.take_front(Star);
  llvm::StringRef After = Entry.substr(Star + 1);
  return Name.size() >= Before.size() + After.size() &&
         Name.starts_with(Before) && Name.ends_with(After);
}

struct NameList {
  std::vector<std::string> Entries;
  bool matches(llvm::StringRef Name) const {
    for (const std::string &E : Entries)
      if (wildcardMatch(E, Name))
        return true;
    return false;
  }
};

struct SiteEntry {
  std::string File;
  unsigned Line;
};

llvm::StringRef trim(llvm::StringRef S) {
  S = S.trim();
  if (size_t Hash = S.find('#'); Hash != llvm::StringRef::npos)
    S = S.take_front(Hash).trim();
  return S;
}

class MoukNoBlockContextCheck : public ClangTidyCheck {
public:
  MoukNoBlockContextCheck(llvm::StringRef Name, ClangTidyContext *Context)
      : ClangTidyCheck(Name, Context),
        ListFile(Options.get("ListFile",
                              "utils/clang-tidy-mooskid/no-block-lists.txt")) {
    loadLists();
  }

  void storeOptions(ClangTidyOptions::OptionMap &Opts) override {
    Options.store(Opts, "ListFile", ListFile);
  }

  void registerMatchers(MatchFinder *Finder) override {
    Finder->addMatcher(callExpr().bind("call"), this);
  }

  void check(const MatchFinder::MatchResult &Result) override {
    const auto *Call = Result.Nodes.getNodeAs<CallExpr>("call");
    if (!Call)
      return;
    const auto *Callee = Call->getDirectCallee();
    if (!hasAnnotate(Callee, MayBlockAnnotation))
      return;

    // Innermost lexically enclosing function. ASTContext::getParents only
    // yields the direct parents, so walk up manually; lambda call operators
    // (whose decl context is the closure record) are skipped, so a lambda
    // body resolves to its surrounding function.
    const FunctionDecl *Fn = nullptr;
    for (DynTypedNode Node = DynTypedNode::create(*Call);;) {
      auto Parents = Result.Context->getParents(Node);
      if (Parents.empty())
        break;
      const DynTypedNode Next = *Parents.begin();
      if ((Fn = Next.get<FunctionDecl>())) {
        if (!Fn->getDeclContext()->isRecord())
          break; // free function (or static member of a namespace-scope fn)
        Fn = nullptr; // lambda closure operator: keep walking
      }
      Node = Next;
    }
    if (!Fn)
      return;

    llvm::StringRef Reason;
    if (hasAnnotate(Fn, NoBlockAnnotation))
      Reason = "annotated moosk_no_block";
    else if (requiresSchedLock(Fn, Result.Context->getLangOpts()))
      Reason = "requires sched_lock";
    else if (Roots.matches(Fn->getQualifiedNameAsString()))
      Reason = "no-block root";
    else
      return;

    if (isAllowed(*Result.SourceManager, *Call, Fn))
      return;

    diag(Call->getBeginLoc(),
         "call to %0 may block, but enclosing function %1 must not block (%2)")
        << Callee->getQualifiedNameAsString() << Fn->getQualifiedNameAsString()
        << std::string(Reason);
  }

private:
  bool isAllowed(const SourceManager &SM, const CallExpr &Call,
                 const FunctionDecl *Fn) const {
    if (AllowNames.matches(Fn->getQualifiedNameAsString()))
      return true;
    llvm::StringRef File = SM.getFilename(Call.getBeginLoc());
    unsigned Line = SM.getSpellingLineNumber(Call.getBeginLoc());
    for (const SiteEntry &S : AllowSites)
      if (S.Line == Line && (File == S.File || File.ends_with("/" + S.File)))
        return true;
    return false;
  }

  void loadLists() {
    std::ifstream In(ListFile);
    if (!In)
      return; // no list file: rule still active, just no roots/allowlist
    enum SectionKind { SecNone, SecRoots, SecAllow } Section = SecNone;
    std::string Line;
    while (std::getline(In, Line)) {
      llvm::StringRef E = trim(Line);
      if (E.empty())
        continue;
      if (E == "[roots]") {
        Section = SecRoots;
        continue;
      }
      if (E == "[allow]") {
        Section = SecAllow;
        continue;
      }
      if (Section == SecRoots) {
        Roots.Entries.push_back(E.str());
      } else if (Section == SecAllow) {
        size_t Colon = E.rfind(':');
        if (Colon != llvm::StringRef::npos) {
          unsigned LineNo = 0;
          if (!E.substr(Colon + 1).getAsInteger(10, LineNo))
            AllowSites.push_back({E.take_front(Colon).str(), LineNo});
        } else {
          AllowNames.Entries.push_back(E.str());
        }
      }
    }
  }

  std::string ListFile;
  NameList Roots;
  NameList AllowNames;
  std::vector<SiteEntry> AllowSites;
};

class MooskidModule : public ClangTidyModule {
public:
  void addCheckFactories(ClangTidyCheckFactories &Factories) override {
    Factories.registerCheck<MoukNoBlockContextCheck>(
        "mooskid-mouk-no-block-context");
  }
};

} // namespace
} // namespace clang::tidy::mooskid

static clang::tidy::ClangTidyModuleRegistry::Add<
    clang::tidy::mooskid::MooskidModule>
    X("mooskid", "moos(k) custom checks (no-block contexts).");

// Anchor so the module registration object is not stripped.
volatile int MooskidAnchorSource = 0;
