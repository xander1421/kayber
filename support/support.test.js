import test from 'node:test';
import assert from 'node:assert/strict';
import worker, { dispatch } from './worker.js';
import { seal, unseal } from '../web/support.js';

const key = 'test-license-1234';
const home = 'https://kayber.vercel.app/';
const env = { MONTHLY_ID: 'pdt_monthly', COLORS_ID: 'pdt_colors' };
test('checkout only uses server-side IDs and never returns an entitlement', async () => {
  const client = { checkoutSessions: { create: async args => {
    assert.deepEqual(args.product_cart, [{ product_id:env.MONTHLY_ID, quantity:1 }]);
    assert.equal(args.return_url, home + '#support');
    return {checkout_url: 'https://test.checkout.dodopayments.com/test'};
  }}};
  assert.deepEqual(await dispatch('checkout',{plan:'monthly', product_id:'another'},env,client,home),
    {url:'https://test.checkout.dodopayments.com/test'});
  assert.equal((await dispatch('checkout',{plan:'annual'},env,client,home)).error,400);
});
test('product scope, invalid keys, cloud isolation and seat release', async () => {
  let product_id = 'pdt_unknown', releases = 0;
  const client = { licenses: {
    activate: async () => ({id:'seat',license_key_id:'account1',product:{product_id}}),
    deactivate: async ({license_key_instance_id}) => {assert.equal(license_key_instance_id,'seat'); releases++;}
  }};
  const call = action => dispatch(action,{key},env,client,home);
  assert.equal((await call('unlock')).error,403);
  product_id = env.COLORS_ID;
  assert.equal((await call('load')).error,403);
  assert.equal((await call('unlock')).plan,'colors');
  product_id = env.MONTHLY_ID;
  env.BACKUPS = {getByName: id => ({load: async () => id})};
  assert.equal(await call('load'),'account1');
  assert.equal(releases,4);
  client.licenses.activate = async () => {throw Error('revoked')};
  await assert.rejects(call('load'), /revoked/);
});
test('disabled without credentials, rejects foreign origins and mixed modes', async () => {
  const request = origin => new Request(home+'plans',{method:'POST', headers:{'Content-Type':'application/json',Origin:origin},body:'{}'});
  assert.equal((await worker.fetch(request('https://other.example'),env)).status,403);
  assert.equal((await worker.fetch(request(home.slice(0,-1)),env)).status,503);
  assert.equal((await worker.fetch(request(home.slice(0,-1)),{...env,DODO_PAYMENTS_API_KEY:'dodo_live_example'})).status,503);
});
test('encrypted history roundtrip, wrong passphrase and tampering', async () => {
  const text = JSON.stringify([{speed_cpm:210,confusions:[['日','木']]}]);
  const data = await seal(text,key);
  assert.equal(await unseal(data,key),text);
  await assert.rejects(unseal(data,'other'));
  await assert.rejects(unseal((data[0]==='A'?'B':'A')+data.slice(1),key));
});

test('hosted links use the configured product and merchant environment only', async () => {
  for (const [mode, host] of [['test_mode','test.checkout.dodopayments.com'],['live_mode','checkout.dodopayments.com']]) {
    const config = {...env, HOSTED_LINKS:'true', DODO_PAYMENTS_ENVIRONMENT:mode};
    const {url} = await dispatch('checkout',{plan:'monthly',price:1},config,null,home);
    const link = new URL(url);
    assert.equal(link.host,host);
    assert.equal(link.pathname,'/buy/pdt_monthly');
    assert.equal(link.searchParams.get('redirect_url'),home+'#support');
    assert.equal(link.searchParams.get('quantity'),'1');
    assert.equal(link.searchParams.has('price'),false);
    assert.equal((await dispatch('checkout',{plan:'other'},config,null,home)).error,400);
  }
});

test('empty production catalog never contacts the payment provider', async () => {
  const env = {HOSTED_LINKS:'true', DODO_PAYMENTS_ENVIRONMENT:'live_mode'};
  assert.deepEqual(await dispatch('plans',{},env,null,home), {products:[],test:false});
  for (const action of ['checkout','unlock','save','load','remove']) {
    assert.equal((await dispatch(action,{key},env,null,home)).error,503);
  }
});
