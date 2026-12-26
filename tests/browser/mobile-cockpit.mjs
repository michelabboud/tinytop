// Run: node tests/browser/mobile-cockpit.mjs (uses the existing Playwright QA toolchain).
// All HTTP is fulfilled from local dashboard assets and fixtures; no daemon or port.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { execFileSync } from 'node:child_process';
import { chromium } from 'playwright';

const assetRoot = new URL('../../agent/assets/dashboard/', import.meta.url);
const snapshot = {
  timestampMs: Date.now(),
  identity: { hostname: 'fixture-host', distro: 'Fixture Linux', uptimeSeconds: 1000 },
  cpu: { usagePercent: 98, cores: 8, perCore: [] },
  memory: { usedPercent: 98, usedBytes: 15e9, totalBytes: 16e9 },
  swap: { usedPercent: 80, usedBytes: 3e9, totalBytes: 4e9 },
  load: { one: 12, five: 10, fifteen: 9, runnable: 8, totalThreads: 100 },
  filesystems: [{ mount: '/', device: '/dev/fixture', filesystem: 'ext4', usedPercent: 98, availableBytes: 1e9, totalBytes: 100e9 }],
  sensors: [{ id: 'cpu', label: 'CPU', chip: 'fixture', kind: 'temperature', value: 95 }],
  processes: [], gpus: [], networkIo: [], diskIo: [],
  pressure: { cpu: { someAvg10: 20 }, memory: { someAvg10: 20 }, io: { someAvg10: 30 } },
};
const browser = await chromium.launch({ headless: true });
try {
  for (const viewport of [{width:280,height:640}, {width:320,height:640}, {width:390,height:844}, {width:760,height:900}, {width:844,height:390}, {width:1280,height:800}]) {
    const context = await browser.newContext({ viewport, hasTouch: true, isMobile: viewport.width < 1120 });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.route('http://tinytop.fixture/**', async route => {
      const name = new URL(route.request().url()).pathname.slice(1) || 'index.html';
      if (name.startsWith('api/')) return route.fulfill({json: {}});
      let body = process.env.TINYTOP_MOBILE_BASE && ['app.js','styles.css'].includes(name)
        ? execFileSync('git', ['show', `${process.env.TINYTOP_MOBILE_BASE}:agent/assets/dashboard/${name}`], {encoding:'utf8'})
        : await readFile(new URL(name, assetRoot), 'utf8');
      if (name === 'app.js') body = body.replace(/startDashboard\(\);\s*$/, 'window.mobileTest = {state, applyLayout, renderCockpit};');
      const contentType = name.endsWith('.css') ? 'text/css' : name.endsWith('.js') ? 'text/javascript' : name.endsWith('.svg') ? 'image/svg+xml' : 'text/html';
      await route.fulfill({ body, contentType });
    });
    await page.goto('http://tinytop.fixture/');
    await page.waitForFunction(() => window.mobileTest);
    for (const layout of ['bento','mission','wallboard']) {
      await page.evaluate(({snapshot,layout}) => {
        const {state,applyLayout,renderCockpit} = window.mobileTest;
        state.lastSnapshot = snapshot;
        state.alertSpeed = 'manual';
        state.thermalRollSec = 0;
        state.secondaryRollSec = 0;
        applyLayout(layout);
        renderCockpit(snapshot);
      }, {snapshot,layout});
      const mobile = viewport.width <= 760 || (viewport.width <= 1120 && viewport.height <= 600);
      const metrics = await page.evaluate(() => ({
        width: document.documentElement.scrollWidth,
        viewport: document.documentElement.clientWidth,
        height: document.documentElement.scrollHeight,
        overflow: getComputedStyle(document.body).overflowY,
        mobile: !!document.querySelector('.cockpit-layout-mobile'),
        kpis: document.querySelector('.cockpit-mobile-kpis') ? getComputedStyle(document.querySelector('.cockpit-mobile-kpis')).gridTemplateColumns.split(' ').length : 0,
        cards: [...document.querySelectorAll('.cockpit-layout-mobile > *')].map(el => el.id || el.className),
        smallTargets: [...document.querySelectorAll('#cockpit-root button')].filter(el => el.getBoundingClientRect().width && (el.getBoundingClientRect().width < 44 || el.getBoundingClientRect().height < 44)).map(el=>el.outerHTML.slice(0,100)),
      }));
      assert.equal(metrics.mobile, mobile, `${layout}: mobile selection ${JSON.stringify(viewport)}`);
      assert.ok(metrics.width <= metrics.viewport, `${layout}: horizontal overflow ${JSON.stringify(metrics)}`);
      if (mobile) {
        assert.equal(metrics.kpis, 2);
        {
          await page.evaluate(() => scrollTo(0,0));
          const clipped = await page.evaluate(() => [...document.querySelectorAll('.cockpit-hud button')].flatMap(button => {
            const r=button.getBoundingClientRect();
            const hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);
            return r.left < 0 || r.right > document.documentElement.clientWidth || r.top < 0 || r.bottom > innerHeight || !button.contains(hit)
              ? [{text:button.textContent, left:r.left,right:r.right,top:r.top,bottom:r.bottom,hit:hit?.tagName}] : [];
          }));
          assert.deepEqual(clipped, [], 'HUD actions fully visible and hit-testable');
        }
        assert.ok(metrics.height > viewport.height, 'vertical document scroll available');
        assert.equal(metrics.overflow, 'auto');
        assert.deepEqual(metrics.smallTargets, [], 'touch targets');
        assert.equal(metrics.cards[0], 'cockpit-status-card');
        assert.equal(metrics.cards[2], 'cockpit-thermals-card');
        assert.equal(metrics.cards.at(-1), 'cockpit-secondary-card');
        // Dispatch DOM touch events to exercise the delegated gesture, not a test copy.
        const swipe = async (id, dx, dy=0, cancel=false) => page.evaluate(({id,dx,dy,cancel}) => {
          const card=document.getElementById(id);
          const touch = (x,y) => new Touch({identifier:1,target:card,clientX:x,clientY:y});
          card.dispatchEvent(new TouchEvent('touchstart',{bubbles:true,touches:[touch(150,150)]}));
          window.mobileTest.renderCockpit(window.mobileTest.state.lastSnapshot);
          if (!card.isConnected) throw new Error('telemetry detached active touch target');
          card.dispatchEvent(new TouchEvent(cancel?'touchcancel':'touchend',{bubbles:true,cancelable:true,touches:[],changedTouches:[touch(150+dx,150+dy)]}));
        }, {id,dx,dy,cancel});
        const slide=()=>page.evaluate(()=>window.mobileTest.state.cockpitThermalSlide);
        const initial=await slide();
        await swipe('cockpit-thermals-card',-100);
        assert.notEqual(await slide(),initial,'left swipe advances');
        await swipe('cockpit-thermals-card',100);
        assert.equal(await slide(),initial,'right swipe returns');
        for(const [dx,dy,cancel] of [[10,0,false],[60,100,false],[-100,0,true]]) {
          await swipe('cockpit-thermals-card',dx,dy,cancel);
          assert.equal(await slide(),initial,'short/vertical/cancelled gesture ignored');
        }
        const alert=()=>page.evaluate(()=>window.mobileTest.state.cockpitAlertPage);
        const before=await alert();
        await swipe('cockpit-status-card',-100);
        assert.notEqual(await alert(),before,'status swipe advances');
        const secondary=()=>page.evaluate(()=>window.mobileTest.state.cockpitSecondarySlide);
        const previous=await secondary();
        await swipe('cockpit-secondary-card',-100);
        assert.notEqual(await secondary(),previous,'secondary swipe advances');
        const multi = await page.evaluate(() => {
          const {state, renderCockpit} = window.mobileTest;
          const before = state.cockpitThermalSlide;
          const card = document.getElementById('cockpit-thermals-card');
          const t = (identifier,clientX) => new Touch({identifier,target:card,clientX,clientY:150});
          card.dispatchEvent(new TouchEvent('touchstart',{bubbles:true,touches:[t(1,150)]}));
          card.dispatchEvent(new TouchEvent('touchmove',{bubbles:true,touches:[t(1,100),t(2,200)]}));
          card.dispatchEvent(new TouchEvent('touchend',{bubbles:true,touches:[],changedTouches:[t(1,50)]}));
          renderCockpit(state.lastSnapshot);
          return before === state.cockpitThermalSlide && card !== document.getElementById('cockpit-thermals-card');
        });
        assert.equal(multi,true,'multi-touch cancels navigation and releases refresh');
        for (const first of ['carousel','hud']) {
          for (const endType of ['touchend','touchcancel']) {
            const result = await page.evaluate(({first,endType}) => {
              const {state,renderCockpit}=window.mobileTest;
              const card=document.getElementById('cockpit-thermals-card');
              const hud=document.getElementById('cockpit-pause-button');
              const before=state.cockpitThermalSlide;
              const carouselTouch=new Touch({identifier:11,target:card,clientX:150,clientY:150});
              const hudTouch=new Touch({identifier:22,target:hud,clientX:50,clientY:50});
              card.dispatchEvent(new TouchEvent('touchstart',{bubbles:true,touches:[carouselTouch]}));
              hud.dispatchEvent(new TouchEvent('touchstart',{bubbles:true,touches:[carouselTouch,hudTouch]}));
              window.dispatchEvent(new Event('resize'));
              const firstTarget=first==='carousel'?card:hud;
              const firstTouch=first==='carousel'?carouselTouch:hudTouch;
              const remainingTouch=first==='carousel'?hudTouch:carouselTouch;
              firstTarget.dispatchEvent(new TouchEvent(endType,{bubbles:true,touches:[remainingTouch],changedTouches:[firstTouch]}));
              const correctFirstRelease=first==='carousel'?!card.isConnected:card.isConnected;
              (first==='carousel'?hud:card).dispatchEvent(new TouchEvent('touchend',{bubbles:true,touches:[],changedTouches:[remainingTouch]}));
              renderCockpit(state.lastSnapshot);
              return {correctFirstRelease, refreshes:!card.isConnected, noNavigation:before===state.cockpitThermalSlide};
            }, {first,endType});
            assert.deepEqual(result,{correctFirstRelease:true,refreshes:true,noNavigation:true},`mixed touch ${first} ${endType} releases only the tracked carousel touch`);
          }
        }
        await page.evaluate(() => {
          const {state,renderCockpit} = window.mobileTest;
          state.daemonSettings.enabledSections = {status:false, thermals:false, history:false, processes:false, filesystem:false, pressure:false};
          renderCockpit({...state.lastSnapshot,sensors:[]});
        });
        assert.equal(await page.locator('.cockpit-layout-mobile > *').count(),1,'disabled sections collapse to KPI band');
        await page.evaluate(() => { window.mobileTest.state.daemonSettings.enabledSections = {}; });
      } else {
        assert.equal(metrics.overflow,'hidden','desktop remains viewport bound');
      }
      console.log(`PASS ${viewport.width}x${viewport.height} ${layout}: layout, overflow, targets, gestures`);
    }
    if (viewport.width === 390) {
      // Resize while native touch holds rendering, with both data polling and rolling paused.
      for (const endType of ['touchcancel','touchend']) {
      await page.setViewportSize(viewport);
      await page.waitForFunction(() => !!document.querySelector('.cockpit-layout-mobile'));
      await page.evaluate(() => {
        const {state,renderCockpit}=window.mobileTest;
        state.paused=true;
        renderCockpit(state.lastSnapshot);
        const card=document.getElementById('cockpit-thermals-card');
        window.heldTouchCard=card;
        const touch=new Touch({identifier:1,target:card,clientX:150,clientY:150});
        card.dispatchEvent(new TouchEvent('touchstart',{bubbles:true,touches:[touch]}));
      });
      await page.setViewportSize({width:1280,height:800});
      await page.evaluate((endType) => {
        window.dispatchEvent(new Event('resize'));
        window.heldTouchCard.dispatchEvent(new TouchEvent(endType,{bubbles:true,touches:[],changedTouches:[]}));
      }, endType);
      assert.equal(await page.locator('.cockpit-layout-mobile').count(),0,`${endType} flushes resize while polling and carousels paused`);
      }
      await page.setViewportSize({width:1280,height:800});
      await page.waitForFunction(() => !document.querySelector('.cockpit-layout-mobile'));
      await page.setViewportSize(viewport);
      await page.waitForFunction(() => !!document.querySelector('.cockpit-layout-mobile'));
      console.log('PASS resizing restores mobile and desktop layouts');
    }
    assert.deepEqual(errors, [], 'browser errors');
    await context.close();
  }
} finally { await browser.close(); }
