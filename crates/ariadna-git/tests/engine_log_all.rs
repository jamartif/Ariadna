//! Historial del grafo completo: `log_page_all` recorre todas las ramas y etiquetas, no solo HEAD.
#![allow(clippy::unwrap_used)]

mod common;

use ariadna_git::GitError;
use common::{os, plain_engine, TestRepo};

#[tokio::test]
async fn el_grafo_completo_ve_otra_rama_cuando_head_va_por_detras() {
    // El caso real: HEAD está en una rama que se quedó atrás y el merge más reciente vive en
    // otra rama. `git log --oneline HEAD` no lo muestra; el grafo completo sí.
    let t = TestRepo::with_initial_commit();
    let base = t.git(&["rev-parse", "HEAD"]).trim().to_owned();
    t.write("vieja.txt", b"vieja\n");
    t.git(&["add", "-A"]);
    t.git(&["commit", "-q", "-m", "trabajo en vieja"]);
    t.git(&["branch", "-M", "vieja"]);

    // `main` avanza y fusiona `vieja`: su punta no es ancestro de HEAD.
    t.git(&["checkout", "-q", "-b", "main", &base]);
    t.write("main.txt", b"main\n");
    t.git(&["add", "-A"]);
    t.git(&["commit", "-q", "-m", "trabajo en main"]);
    t.git(&["merge", "-q", "--no-ff", "vieja", "-m", "merge de vieja"]);
    let merge = t.git(&["rev-parse", "HEAD"]).trim().to_owned();

    // HEAD vuelve a la rama vieja, que va por detrás.
    t.git(&["checkout", "-q", "vieja"]);

    let engine = plain_engine();
    let repo = engine.open_repository(t.path()).await.unwrap();
    let head = engine.log_page(&repo, 0, 50).await.unwrap();
    assert!(
        !head.iter().any(|c| c.sha == merge),
        "el merge de main no está en el historial de HEAD"
    );
    let todo = engine.log_page_all(&repo, 0, 50).await.unwrap();
    assert!(
        todo.iter().any(|c| c.sha == merge),
        "el grafo completo tiene que ver el merge de la otra rama: {:?}",
        todo.iter().map(|c| c.sha.clone()).collect::<Vec<_>>()
    );
}

/// Con dos ramas divergentes y una etiqueta, el historial de HEAD no ve la otra rama; el del
/// grafo completo (lo que pinta la vista por defecto) sí.
#[tokio::test]
async fn el_historial_completo_incluye_otras_ramas_y_etiquetas() {
    let t = TestRepo::with_initial_commit();
    let base = t.git(&["rev-parse", "HEAD"]).trim().to_owned();
    t.write("main.txt", b"main\n");
    let main_commit = t.commit_all("trabajo en main");
    t.git(&["branch", "lateral"]);

    // Un commit en la rama lateral que main no tiene.
    t.git(&["checkout", "-q", "lateral"]);
    t.write("lateral.txt", b"lateral\n");
    let lateral_commit = t.commit_all("trabajo en lateral");
    t.git(&["checkout", "-q", "main"]);

    // Una etiqueta anotada sobre el commit inicial.
    t.git(&["tag", "-a", "v1", "-m", "primera", &base]);

    let engine = plain_engine();
    let repo = engine.open_repository(t.path()).await.unwrap();

    let head = engine.log_page(&repo, 0, 50).await.unwrap();
    let shas: Vec<&str> = head.iter().map(|c| c.sha.as_str()).collect();
    assert!(shas.contains(&main_commit.as_str()), "main está en HEAD");
    assert!(
        !shas.contains(&lateral_commit.as_str()),
        "la rama lateral no se ve desde HEAD: {shas:?}"
    );

    let all = engine.log_page_all(&repo, 0, 50).await.unwrap();
    let all_shas: Vec<&str> = all.iter().map(|c| c.sha.as_str()).collect();
    assert!(all_shas.contains(&main_commit.as_str()), "main en el grafo");
    assert!(
        all_shas.contains(&lateral_commit.as_str()),
        "la rama lateral aparece en el grafo completo: {all_shas:?}"
    );
    assert!(
        all_shas.contains(&base.as_str()),
        "el commit etiquetado aparece"
    );
    // El orden topológico nunca pone a un padre antes que a su hijo.
    let pos = |sha: &str| all_shas.iter().position(|s| *s == sha);
    assert!(
        pos(&lateral_commit) < pos(&base),
        "el padre va después del hijo"
    );

    // La búsqueda también ve la otra rama cuando el ámbito es todo el repositorio.
    let found = engine.search_log_all(&repo, "lateral", 10).await.unwrap();
    assert!(
        found.iter().any(|c| c.sha == lateral_commit),
        "search_all_log encuentra el commit de la otra rama"
    );
    // Y no lo encuentra buscando solo en HEAD.
    let only_head = engine.search_log(&repo, "lateral", 10).await.unwrap();
    assert!(only_head.iter().all(|c| c.sha != lateral_commit));

    // Comprobación directa de los argumentos que usa el motor para el grafo completo.
    let out = t.git(&["log", "--all", "--date-order", "--format=%H"]);
    assert!(out.contains(&lateral_commit));
    let _ = os(&["log"]);
}

/// El stash **no** entra en el grafo, y las exclusiones solo funcionan si van delante de `--all`
/// (en git `--exclude` afecta únicamente a la siguiente opción `--all`/`--branches`/`--glob`).
/// Sin este caso, poner las exclusiones detrás de `--all` pasaría desapercibido: el stash aparecería
/// en el grafo y nadie lo notaría.
#[tokio::test]
async fn el_stash_y_las_refs_internas_no_entran_en_el_grafo() {
    let t = TestRepo::with_initial_commit();
    let base = t.git(&["rev-parse", "HEAD"]).trim().to_owned();

    // Un commit que solo vive en `refs/stash`: el árbol modificado que se guarda al hacer stash.
    t.write("secreto.txt", b"contenido que no esta en ninguna rama\n");
    t.git(&["add", "secreto.txt"]);
    t.git(&["stash", "push", "-q", "-m", "cambio aparcado"]);
    let stash = t.git(&["rev-parse", "refs/stash"]).trim().to_owned();
    assert!(!stash.is_empty(), "el stash existe");

    // Un commit que solo cuelga de una ref interna del producto (`refs/ariadna/*`): tampoco es
    // historia del proyecto.
    t.git(&["checkout", "-q", "-b", "interna"]);
    t.write("interna.txt", b"interna\n");
    let interna = t.commit_all("solo en la ref interna");
    t.git(&["checkout", "-q", "main"]);
    t.git(&["branch", "-D", "interna"]);
    t.git(&["update-ref", "refs/ariadna/estado", &interna]);

    // Control: sin exclusiones, `git log --all` los ve a los dos (si no, el test sería vacío).
    let todo_git = t.git(&["log", "--all", "--format=%H"]);
    assert!(
        todo_git.contains(&stash),
        "el stash es alcanzable por --all sin exclusiones"
    );
    assert!(
        todo_git.contains(&interna),
        "el commit de refs/ariadna es alcanzable por --all sin exclusiones"
    );

    let engine = plain_engine();
    let repo = engine.open_repository(t.path()).await.unwrap();
    let grafo = engine.log_page_all(&repo, 0, 200).await.unwrap();
    let shas: Vec<&str> = grafo.iter().map(|c| c.sha.as_str()).collect();
    assert!(
        !shas.contains(&stash.as_str()),
        "el stash no puede aparecer en el grafo: {shas:?}"
    );
    assert!(
        !shas.contains(&interna.as_str()),
        "refs/ariadna/* tampoco entra en el grafo: {shas:?}"
    );
    // Lo que sí tiene que estar sigue estando.
    assert!(shas.contains(&base.as_str()), "el commit de la rama sigue");
}

/// Caso medido en el repo real: ramas que **solo** existen en el remoto, nombres con varias barras y
/// paginación. El grafo completo tiene que verlas y ninguna página puede perder commits.
#[tokio::test]
async fn el_grafo_completo_ve_ramas_solo_remotas_y_pagina_sin_perder_nada() {
    let t = TestRepo::with_initial_commit();
    let base = t.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let _bare = t.with_bare_origin();
    t.git(&["push", "-q", "origin", "main"]);

    // HEAD se queda en `main`; la rama nace en el remoto y aquí no existe como local.
    t.git(&["checkout", "-q", "-b", "ccr-466506c4-f6y78p", &base]);
    t.write("remota.txt", b"remota\n");
    let solo_remota = t.commit_all("trabajo solo en el remoto");
    t.git(&["push", "-q", "origin", "ccr-466506c4-f6y78p"]);
    t.git(&["checkout", "-q", "main"]);
    t.git(&["branch", "-D", "ccr-466506c4-f6y78p"]);
    t.git(&["fetch", "-q", "origin"]);
    // Se borra la referencia local de la rama: solo queda `remotes/origin/...`.
    assert!(t
        .git(&["branch", "--list", "ccr-466506c4-f6y78p"])
        .trim()
        .is_empty());

    // Nombre con varias barras, también solo en el remoto.
    t.git(&[
        "checkout",
        "-q",
        "-b",
        "claude/ariadna-amend-epoch-fix-bgz9lc",
        &base,
    ]);
    t.write("barras.txt", b"barras\n");
    let varias_barras = t.commit_all("trabajo con nombre de varias barras");
    t.git(&[
        "push",
        "-q",
        "origin",
        "claude/ariadna-amend-epoch-fix-bgz9lc",
    ]);
    t.git(&["checkout", "-q", "main"]);
    t.git(&["branch", "-D", "claude/ariadna-amend-epoch-fix-bgz9lc"]);
    t.git(&["fetch", "-q", "origin"]);

    let engine = plain_engine();
    let repo = engine.open_repository(t.path()).await.unwrap();

    // 1. La enumeración de referencias coincide con `for-each-ref` de ramas y remotas.
    let locales = engine.branches(&repo).await.unwrap();
    let remotas = engine.remote_tracking_branches(&repo).await.unwrap();
    let esperadas: Vec<String> = t
        .git(&[
            "for-each-ref",
            "--format=%(refname:lstrip=2)",
            "refs/heads",
            "refs/remotes",
        ])
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty() && !l.ends_with("/HEAD"))
        .collect();
    let mut vistas: Vec<String> = locales
        .iter()
        .chain(remotas.iter())
        .map(|b| b.name.clone())
        .collect();
    vistas.sort();
    let mut esperadas_ordenadas = esperadas.clone();
    esperadas_ordenadas.sort();
    assert_eq!(
        vistas, esperadas_ordenadas,
        "el panel lista las mismas refs que git"
    );

    // 2. Sus commits salen en el grafo completo y no en el de HEAD.
    let head = engine.log_page(&repo, 0, 50).await.unwrap();
    assert!(!head
        .iter()
        .any(|c| c.sha == solo_remota || c.sha == varias_barras));
    let todo = engine.log_page_all(&repo, 0, 50).await.unwrap();
    let shas: Vec<&str> = todo.iter().map(|c| c.sha.as_str()).collect();
    assert!(
        shas.contains(&solo_remota.as_str()),
        "rama solo remota: {shas:?}"
    );
    assert!(
        shas.contains(&varias_barras.as_str()),
        "nombre con varias barras: {shas:?}"
    );

    // 3. Paginando de uno en uno no se pierde ni se repite ningún commit.
    let total = engine.log_page_all(&repo, 0, 500).await.unwrap();
    let mut paginado: Vec<String> = Vec::new();
    for skip in 0..total.len() {
        let pagina = engine.log_page_all(&repo, skip, 1).await.unwrap();
        assert_eq!(pagina.len(), 1, "skip {skip} devuelve un commit");
        paginado.push(pagina[0].sha.clone());
    }
    let esperado: Vec<String> = total.iter().map(|c| c.sha.clone()).collect();
    assert_eq!(
        paginado, esperado,
        "las páginas coinciden con la lista completa"
    );
}
/// Criterio medible del historial completo: lo que el panel puede **listar** tiene que ser
/// exactamente lo que hay en git — ramas, remotas, etiquetas, `refs/pull` y los worktrees —
/// y sus commits tienen que salir en el grafo. Ni una de más ni una de menos.
#[tokio::test]
async fn el_panel_lista_exactamente_las_mismas_referencias_que_git() {
    let t = TestRepo::with_initial_commit();
    let base = t.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let _bare = t.with_bare_origin();
    t.git(&["push", "-q", "origin", "main"]);

    // Rama que solo existe en el remoto.
    t.git(&["checkout", "-q", "-b", "solo-remota", &base]);
    t.write("remota.txt", b"x\n");
    let solo_remota = t.commit_all("solo en el remoto");
    t.git(&["push", "-q", "origin", "solo-remota"]);
    t.git(&["checkout", "-q", "main"]);
    t.git(&["branch", "-D", "solo-remota"]);
    t.git(&["fetch", "-q", "origin"]);

    // Etiqueta.
    t.git(&["tag", "-a", "v1.0", "-m", "version 1.0"]);

    // Una ref de pull request (como las que deja `git fetch origin refs/pull/*`).
    t.write("pr.txt", b"pr\n");
    let pull = t.commit_all("trabajo de una PR");
    t.git(&["reset", "-q", "--hard", &base]);
    t.git(&["update-ref", "refs/pull/7/head", &pull]);

    // Worktree aparte en «detached HEAD» con un commit que no está en ninguna rama.
    let wt_dir = tempfile::tempdir().unwrap();
    let wt = wt_dir.path().join("wt");
    t.git(&[
        "worktree",
        "add",
        "-q",
        "--detach",
        wt.to_str().unwrap(),
        &base,
    ]);
    std::fs::write(wt.join("wt.txt"), b"wt\n").unwrap();
    let st = std::process::Command::new(common::git_path())
        .args(["add", "-A"])
        .current_dir(&wt)
        .status()
        .unwrap();
    assert!(st.success());
    let st = std::process::Command::new(common::git_path())
        .args(["commit", "-q", "-m", "trabajo en otro worktree"])
        .current_dir(&wt)
        .status()
        .unwrap();
    assert!(st.success());
    let wt_head = String::from_utf8(
        std::process::Command::new(common::git_path())
            .args(["rev-parse", "HEAD"])
            .current_dir(&wt)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();

    let engine = plain_engine();
    let repo = engine.open_repository(t.path()).await.unwrap();

    // 1. Lo que el panel lista == for-each-ref (heads, remotes, tags, pull) y los worktrees.
    let mut listadas: Vec<String> = Vec::new();
    for b in engine.branches(&repo).await.unwrap() {
        listadas.push(format!("refs/heads/{}", b.name));
    }
    for b in engine.remote_tracking_branches(&repo).await.unwrap() {
        listadas.push(format!("refs/remotes/{}", b.name));
    }
    for tg in engine.tags(&repo).await.unwrap() {
        listadas.push(format!("refs/tags/{}", tg.name));
    }
    for b in engine.pull_refs(&repo).await.unwrap() {
        // `pull_refs` ya devuelve la referencia completa (`refs/pull/7/head`).
        listadas.push(b.name);
    }
    let worktrees = engine.worktrees(&repo).await.unwrap();
    assert!(
        worktrees.iter().any(|w| w.head == wt_head && w.detached),
        "el worktree detached aparece con su HEAD: {worktrees:?}"
    );

    let esperadas: Vec<String> = t
        .git(&[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
            "refs/pull",
        ])
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty() && !l.ends_with("/HEAD"))
        .collect();
    listadas.sort();
    let mut esperadas = esperadas;
    esperadas.sort();
    assert_eq!(
        listadas, esperadas,
        "el panel no lista las mismas refs que git"
    );

    // 2. Los commits de esas refs salen en el grafo completo.
    let todo = engine.log_page_all(&repo, 0, 200).await.unwrap();
    let shas: Vec<&str> = todo.iter().map(|c| c.sha.as_str()).collect();
    assert!(shas.contains(&solo_remota.as_str()), "rama solo remota");
    assert!(shas.contains(&pull.as_str()), "refs/pull/7/head");
    assert!(
        shas.contains(&wt_head.as_str()),
        "HEAD del worktree detached"
    );

    // 3. Y el de HEAD solo no los tiene.
    let head = engine.log_page(&repo, 0, 200).await.unwrap();
    let head_shas: Vec<&str> = head.iter().map(|c| c.sha.as_str()).collect();
    assert!(!head_shas.contains(&pull.as_str()));
    assert!(!head_shas.contains(&wt_head.as_str()));
}

/// `log_ref_page`: el historial de una rama (local o remota) sin hacer checkout, y un error claro
/// con una referencia que no existe (la interfaz no se puede quedar cargando). Incluye argumentos
/// que git interpretaría como opciones o rangos: tienen que rechazarse **antes** de ejecutar git.
#[tokio::test]
async fn el_historial_por_referencia_no_toca_head_y_falla_claro_con_una_inexistente() {
    let t = TestRepo::with_initial_commit();
    let base = t.git(&["rev-parse", "HEAD"]).trim().to_owned();
    t.git(&["checkout", "-q", "-b", "otra"]);
    t.write("otra.txt", b"otra\n");
    t.git(&["add", "-A"]);
    t.git(&["commit", "-q", "-m", "commit en otra"]);
    let punta = t.git(&["rev-parse", "HEAD"]).trim().to_owned();
    // Una «remota» simulada: refs/remotes/origin/otra apunta a la misma punta.
    t.git(&["update-ref", "refs/remotes/origin/otra", &punta]);
    t.git(&["checkout", "-q", "-"]);

    let engine = plain_engine();
    let repo = engine.open_repository(t.path()).await.unwrap();
    let head = engine.log_page(&repo, 0, 10).await.unwrap();
    assert!(
        head.iter().all(|c| c.sha != punta),
        "HEAD no ve el commit de la otra rama"
    );

    let local = engine.log_ref_page(&repo, "otra", 0, 10).await.unwrap();
    assert_eq!(local.first().map(|c| c.sha.as_str()), Some(punta.as_str()));
    assert!(local.iter().any(|c| c.sha == base));
    let remota = engine
        .log_ref_page(&repo, "origin/otra", 0, 10)
        .await
        .unwrap();
    assert_eq!(remota.first().map(|c| c.sha.as_str()), Some(punta.as_str()));
    // Paginar con `skip` salta commits.
    let tras = engine.log_ref_page(&repo, "otra", 1, 10).await.unwrap();
    assert_eq!(tras.first().map(|c| c.sha.as_str()), Some(base.as_str()));

    assert!(engine
        .log_ref_page(&repo, "no-existe", 0, 10)
        .await
        .is_err());

    // Una referencia que parece una opción de git no puede llegar a `git log`. Se comprueba con una
    // ruta **temporal de verdad** (no `/tmp/x`, que no existe en Windows) y se exige que git no haya
    // escrito el archivo: sin esa comprobación, el test pasaba aunque la validación fallara por otro
    // motivo.
    let dir = tempfile::tempdir().unwrap();
    let salida = dir.path().join("no-debe-existir.txt");
    let inyeccion = format!("--output={}", salida.to_str().unwrap());
    assert!(
        engine.log_ref_page(&repo, &inyeccion, 0, 10).await.is_err(),
        "una opción de git se rechaza"
    );
    assert!(
        !salida.exists(),
        "git no debe escribir el archivo de --output"
    );

    // `-` (stdin) y un rango (`HEAD..otra`) tampoco son nombres de referencia.
    assert!(engine.log_ref_page(&repo, "-", 0, 10).await.is_err());
    assert!(engine
        .log_ref_page(&repo, "HEAD..otra", 0, 10)
        .await
        .is_err());
    // Un salto de línea en la «referencia» es una inyección de argumentos disfrazada.
    let salida2 = dir.path().join("no-debe-existir-2.txt");
    let inyeccion2 = format!("otra\n--output={}", salida2.to_str().unwrap());
    assert!(engine
        .log_ref_page(&repo, &inyeccion2, 0, 10)
        .await
        .is_err());
    assert!(
        !salida2.exists(),
        "el salto de línea no debe colar la opción"
    );
}

/// `log_ref_page` resuelve la referencia a un commit **antes** de pedir el historial, así
/// que un rev con `:` no puede colarse como si fuera una rama: `HEAD:README.md` nombra un
/// blob (el contenido de un fichero) y `:/texto` es una búsqueda por mensaje, y ninguno de
/// los dos tiene por qué ser un commit. Antes del arreglo la lista negra no cubría el `:`
/// y git aceptaba ambos. También se comprueba que una referencia buena sigue devolviendo
/// su página (el camino normal no se rompe).
#[tokio::test]
async fn el_historial_por_referencia_rechaza_revs_con_dos_puntos_que_no_son_commits() {
    let t = TestRepo::with_initial_commit();
    let base = t.git(&["rev-parse", "HEAD"]).trim().to_owned();
    t.git(&["checkout", "-q", "-b", "otra"]);
    t.write("otra.txt", b"otra\n");
    t.git(&["add", "-A"]);
    t.git(&["commit", "-q", "-m", "commit en otra"]);
    let punta = t.git(&["rev-parse", "HEAD"]).trim().to_owned();
    t.git(&["checkout", "-q", "main"]);

    let engine = plain_engine();
    let repo = engine.open_repository(t.path()).await.unwrap();

    // `HEAD:README.md` apunta al BLOB del fichero, no a un commit: tiene que rechazarse
    // con `InvalidReference`, y no devolver «el historial de un fichero» ni nada parecido.
    match engine.log_ref_page(&repo, "HEAD:README.md", 0, 10).await {
        Err(GitError::InvalidReference(r)) => assert_eq!(r, "HEAD:README.md"),
        otra_cosa => panic!("HEAD:README.md debe rechazarse, salió: {otra_cosa:?}"),
    }

    // `:/texto` busca un commit por su mensaje. Con la resolución previa se rechaza (no es
    // una referencia); y si una versión de git llegara a resolverla, lo devuelto tendría
    // que ser un commit de verdad: SHA de 40 hex y presente en el repo. Nunca un blob ni
    // una búsqueda inesperada.
    // El primero (con espacios) lo rechaza la validación de argumento; el segundo llega
    // hasta el rev-parse y es el que ejercita la resolución de verdad.
    for rev in [":/commit en otra", ":/commit"] {
        match engine.log_ref_page(&repo, rev, 0, 10).await {
            Err(GitError::InvalidReference(_)) => {}
            Ok(commits) => {
                for c in &commits {
                    assert_eq!(c.sha.len(), 40, "el SHA tiene que ser de 40 hex: {}", c.sha);
                    assert!(c.sha.bytes().all(|b| b.is_ascii_hexdigit()));
                    // Presente en el repo: si el objeto no existe como commit, `cat-file -e`
                    // falla el test.
                    t.git(&["cat-file", "-e", &format!("{}^{{commit}}", c.sha)]);
                }
            }
            otra_cosa => panic!("{rev} debe rechazarse o dar commits reales, salió: {otra_cosa:?}"),
        }
    }

    // El camino normal no se rompe: una referencia buena sigue devolviendo su página
    // (ahora al log le llega el SHA resuelto, no el nombre).
    let local = engine.log_ref_page(&repo, "otra", 0, 10).await.unwrap();
    assert_eq!(local.first().map(|c| c.sha.as_str()), Some(punta.as_str()));
    assert!(local.iter().any(|c| c.sha == base));
    let tras = engine.log_ref_page(&repo, "otra", 1, 10).await.unwrap();
    assert_eq!(tras.first().map(|c| c.sha.as_str()), Some(base.as_str()));
    let head = engine.log_ref_page(&repo, "HEAD", 0, 10).await.unwrap();
    assert_eq!(head.first().map(|c| c.sha.as_str()), Some(base.as_str()));
}
