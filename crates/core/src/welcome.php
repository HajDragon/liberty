<!doctype html>
<meta charset="utf-8">
<title>Devstack is running</title>
<style>
  body { font: 17px/1.6 Georgia, serif; display: grid; place-items: center; min-height: 100vh; margin: 0;
         background: linear-gradient(135deg, #10142a, #0d2a30); color: #eef1ff; }
  main { padding: 2rem 3rem; border-radius: 24px; background: #ffffff12; border: 1px solid #ffffff2a; }
</style>
<main>
  <h1>Devstack is running</h1>
  <p>PHP <?= htmlspecialchars(PHP_VERSION) ?></p>
  <p>Put a project folder in <code>www</code> and open <code>http://folder-name.test</code>.</p>
</main>
